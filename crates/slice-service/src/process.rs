//! Tek bir oyun sunucusu sürecini baştan sona yönetir.

use std::{
    collections::{HashMap, VecDeque},
    path::Path,
    process::{ExitStatus, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use slice_proto::{Event, Item, Line, LineKind, State, Stats};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader},
    process::Command,
    sync::{mpsc, oneshot},
};

use crate::{
    Result,
    allow::{self, Door},
    console::{self, News, Parsed},
    files,
    flood::{Gate, Skipped},
    give::{self, Giving, Order},
    harmwork::Wait,
    hold::{self, Hold},
    manage, mcstaff, oldest, restart,
    rules::{self, Dialog},
    service::Instance,
    told::{self, Told},
    track::Tracker,
};

pub const FLOOD_NEWS: Duration = Duration::from_secs(10);

pub enum Input {
    Console(String),
    /// Minecraft: konsolda ne kendisi ne yanıtı görünen komut.
    Whisper(String),
    /// `name` yoksa izin listesini açar ya da kapatır.
    Allow {
        name: Option<String>,
        on: bool,
        reply: oneshot::Sender<Result<()>>,
    },
    /// Oyun ayarını sorar ya da değiştirir.
    Rule {
        command: String,
        expect: rules::Expect,
        shown: bool,
        /// Yanıt için beklenecek en uzun süre.
        patience: Duration,
        reply: oneshot::Sender<rules::Answer>,
    },
    /// Dünyayı diske yazdırır; yazılınca (ya da yazılamayınca) haber verir.
    Save {
        reply: oneshot::Sender<()>,
        /// Az önceki kayıt yetmez.
        fresh: bool,
    },
    /// CoreProtect'e geri aldırır.
    Undo {
        command: String,
        reply: oneshot::Sender<Result<()>>,
    },
    /// Oyuncuya eşya verir. Yanıt: verilen adet ve sonuç.
    Give {
        order: Order,
        reply: oneshot::Sender<(u32, Result<()>)>,
    },
    /// Birlikte, araya başka komut girmeden yazılacaklar. Konsolda yalnızca `shown` görünür.
    Steps {
        shown: String,
        steps: Vec<String>,
    },
    /// Rust: komutun ilk yanıtı. Yanıt gelmezse gönderici düşer.
    Ask {
        command: String,
        reply: oneshot::Sender<String>,
    },
    /// Rust: haritadaki araçlar ve dolaplar.
    Things {
        reply: oneshot::Sender<Vec<slice_proto::Thing>>,
    },
    /// Yedek için dünyayı diske yazdırıp kaydı durdurur.
    Hold(hold::Asker),
    Stop,
    Inventory {
        player: String,
        reply: oneshot::Sender<Option<Vec<Item>>>,
    },
}

/// Çalışan sürecin kaydı. Servis çökerse açık kalan süreci tanımaya yarar.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Running {
    pid: u32,
    /// Aynı numarayı sonradan alan başka bir programı kapatmayalım.
    started: u64,
}

impl Running {
    pub fn of(pid: u32) -> Option<Self> {
        let started = system_with(pid)?.process(Pid::from_u32(pid))?.start_time();
        Some(Self { pid, started })
    }

    /// Numara gerçekten bu programa aitse.
    pub fn named(pid: u32, name: &str) -> Option<Self> {
        let system = system_with(pid)?;
        let process = system.process(Pid::from_u32(pid))?;
        let same = process.name().to_string_lossy().starts_with(name);
        same.then(|| process.start_time())
            .map(|started| Self { pid, started })
    }

    pub fn pid(self) -> u32 {
        self.pid
    }

    pub fn alive(self) -> bool {
        system_with(self.pid)
            .as_ref()
            .and_then(|system| system.process(Pid::from_u32(self.pid)))
            .is_some_and(|p| {
                p.start_time() == self.started && p.status() != sysinfo::ProcessStatus::Zombie
            })
    }

    /// Kapanmasını ister; Windows'ta böyle bir istek yoktur, `false` döner.
    pub fn ask_to_end(self) -> bool {
        let system = system_with(self.pid);
        let process = (system.as_ref()).and_then(|s| s.process(Pid::from_u32(self.pid)));
        (process.and_then(|p| p.kill_with(sysinfo::Signal::Term))).unwrap_or(false)
    }

    /// Önce kibarca (Unix'te SIGTERM; Java dünyayı kaydedip çıkar), olmazsa zorla.
    pub async fn close(self, patience: Duration) {
        let kill = |signal| {
            let system = system_with(self.pid);
            let process = (system.as_ref()).and_then(|s| s.process(Pid::from_u32(self.pid)));
            process.and_then(|p| p.kill_with(signal)).unwrap_or(false)
        };
        if self.alive() && kill(sysinfo::Signal::Term) {
            let end = Instant::now() + patience;
            while self.alive() && Instant::now() < end {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
        if self.alive() {
            kill(sysinfo::Signal::Kill);
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }
}

fn system_with(pid: u32) -> Option<System> {
    let mut system = System::new().ok()?;
    refresh(&mut system, pid);
    Some(system)
}

fn refresh(system: &mut System, pid: u32) {
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[Pid::from_u32(pid)]),
        true,
        ProcessRefreshKind::nothing().with_cpu().with_memory(),
    );
}

/// Windows'ta konsol penceresi açılmasın.
pub fn hide_window(command: &mut Command) {
    #[cfg(windows)]
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    #[cfg(not(windows))]
    let _ = command;
}

/// Servise gelen Ctrl+C oyuna ulaşmasın diye ayrı gruba koyar, pencere açtırmaz.
pub fn detach(command: &mut Command) {
    #[cfg(unix)]
    command.process_group(0);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000 | 0x0000_0200); // + CREATE_NEW_PROCESS_GROUP
}

/// Süreci başlatır.
///
/// `start`: türün kendi argümanları. Kullanıcının Java ayarları bizim bellek sınırımızdan
/// önce gelir; ikisi de `-Xmx` verirse Java sonuncuyu kullanır.
pub fn spawn(
    java: &Path,
    folder: &Path,
    memory_mb: u32,
    start: &[String],
    no_gui: &str,
) -> Result<tokio::process::Child> {
    let mut command = Command::new(java);
    let own = start.iter().filter(|arg| arg.starts_with("@user_")).count();
    let (user, start) = start.split_at(own);
    command
        .args(user)
        .arg(format!("-Xms{}M", memory_mb.min(512)))
        .arg(format!("-Xmx{memory_mb}M"))
        .args([
            "-Dfile.encoding=UTF-8",
            "-Dstdin.encoding=UTF-8",
            "-Dstdout.encoding=UTF-8",
            "-Dstderr.encoding=UTF-8",
            "-Dterminal.jline=false",
            "-Dterminal.ansi=false",
        ])
        .args(start)
        .arg(no_gui)
        .current_dir(folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    detach(&mut command);
    command
        .spawn()
        .map_err(|e| format!("Sunucu başlatılamadı: {e}"))
}

/// Süreç bitene kadar çalışır ve son durumu döndürür.
pub async fn supervise(
    instance: &Arc<Instance>,
    mut child: tokio::process::Child,
    input: &mut mpsc::Receiver<Input>,
    stop_after: Duration,
) -> State {
    let pid = child.id();
    let (send_line, mut lines) = mpsc::channel(1024);
    let skipped = Arc::new(Skipped::default());
    let mut warned: Option<Instant> = None;
    if let Some(out) = child.stdout.take() {
        tokio::spawn(read_lines(out, false, send_line.clone(), skipped.clone()));
    }
    if let Some(err) = child.stderr.take() {
        tokio::spawn(read_lines(err, true, send_line.clone(), skipped.clone()));
    }
    drop(send_line);
    // Takılan süreç borusunu okumazsa yazmak bekletir; döngü beklemesin diye ayrı görev.
    let (stdin, mut commands) = mpsc::channel::<String>(256);
    if let Some(mut pipe) = child.stdin.take() {
        tokio::spawn(async move {
            while let Some(line) = commands.recv().await {
                if pipe
                    .write_all(format!("{line}\n").as_bytes())
                    .await
                    .is_err()
                    || pipe.flush().await.is_err()
                {
                    break;
                }
            }
        });
    }

    let (software, version) = {
        let data = instance.lock();
        let installed = data.record.installed.as_ref();
        (data.record.software, installed.map(|i| i.version.clone()))
    };
    let old = oldest::is_old(version.as_deref());
    let mut watch = Watch {
        instance,
        reader: console::Reader::default(),
        tracker: Tracker::new(software, version.as_deref()),
        ready: false,
        eula: false,
        errors: VecDeque::new(),
        hold: None,
        door: Door::default(),
        giving: Giving::default(),
        undo: None,
        dialog: Dialog::default(),
        knocks: HashMap::new(),
        titled: None,
        commands: stdin.clone(),
        old,
        no_flush: oldest::no_flush(version.as_deref()),
        quiet: QuietSave::default(),
    };
    let mut meter = pid.and_then(Meter::new);
    let mut tick = tokio::time::interval(Duration::from_millis(500));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut deadline: Option<Instant> = None;
    let mut killed = false;

    let status = loop {
        tokio::select! {
            status = child.wait() => break status,
            Some((raw, stderr)) = lines.recv() => {
                watch.line(&raw, stderr);
                // Çantaya bakan, süren soruların bitmesini bir sonraki tura dek beklemesin.
                if watch.tracker.bag_wanted() {
                    ask(&mut watch, &stdin, deadline.is_none());
                }
            }
            Some(message) = input.recv() => match message {
                Input::Console(line) => {
                    watch.tracker.user_typed(Instant::now());
                    if let Some(hold) = &mut watch.hold {
                        hold.typed(&line);
                    }
                    if stdin.try_send(line.clone()).is_ok() {
                        instance.say(LineKind::Command, line);
                    } else {
                        let text = "Sunucu komutları okumuyor, komut iletilemedi.";
                        instance.say(LineKind::Warn, text.into());
                    }
                }
                Input::Whisper(command) => {
                    watch.titled = watch.titled.max(command.starts_with("title ").then(Instant::now));
                    watch.send(&command);
                }
                // Rust'ın.
                Input::Ask { .. } | Input::Things { .. } => {}
                Input::Stop => if deadline.is_none() {
                    if let Some(command) = watch.hold.take().and_then(Hold::stop) {
                        watch.send(command);
                    }
                    // Yer yoksa süre dolunca zorla kapatılır.
                    let _ = stdin.try_send("stop".into());
                    deadline = Some(Instant::now() + stop_after);
                },
                Input::Allow { name, on, reply } => {
                    let command = watch.door.ask(name, on, reply, Instant::now());
                    watch.send_some(command.as_deref());
                }
                Input::Rule { command, expect, shown, patience, reply } => {
                    // Yazılamazsa soran, gönderici düşünce öğrenir.
                    if stdin.try_send(command.clone()).is_ok() {
                        watch.dialog.ask(expect, shown, reply, Instant::now() + patience);
                        if shown {
                            instance.say(LineKind::Command, command);
                        }
                    }
                }
                Input::Save { reply, fresh } => {
                    watch.tracker.want_save(reply, fresh, Instant::now());
                    ask(&mut watch, &stdin, deadline.is_none());
                }
                Input::Give { order, reply } => {
                    let command = watch.giving.ask(order, reply, Instant::now());
                    watch.show(command);
                }
                Input::Steps { shown, steps } => {
                    // Yarısı yazılmasın; yazılmazsa soran, yerin değişmediğini görür.
                    if stdin.capacity() >= steps.len() {
                        steps.into_iter().for_each(|step| watch.send(&step));
                        instance.say(LineKind::Command, shown);
                    }
                }
                Input::Undo { command, reply } => {
                    // Dünyayı değiştirdiği için kullanıcı yazmış gibi konsolda görünür.
                    watch.tracker.user_typed(Instant::now());
                    watch.send(&command);
                    instance.say(LineKind::Command, command);
                    watch.undo = Some(Wait::new(reply, Instant::now()));
                }
                Input::Hold(asker) => {
                    let refusal = if !watch.ready || deadline.is_some() {
                        Some("Sunucu şu an yedeklenemez.")
                    } else if watch.hold.is_some() {
                        Some("Önceki yedeğin kaydı henüz açılmadı. Biraz sonra yeniden deneyin.")
                    } else {
                        None
                    };
                    if let Some(refusal) = refusal {
                        let _ = asker.send(Err(refusal.into()));
                        continue;
                    }
                    let users = watch.tracker.is_saving_off();
                    // Servis bu arada çökerse yenisi kaydın kapalı kaldığını bilsin.
                    instance.mark_saving_off(true);
                    watch.hold = Some(Hold::new(asker, users, Instant::now(), !watch.no_flush));
                    watch.send("save-off");
                }
                Input::Inventory { player, reply } => {
                    watch.tracker.want_inventory(player, reply);
                    ask(&mut watch, &stdin, deadline.is_none());
                }
            },
            () = released(&mut watch.hold) => {
                let command = watch.hold.as_mut().and_then(|h| h.turn_on(Instant::now()));
                watch.after_hold(command);
            },
            _ = tick.tick() => {
                // Sel sürerken on saniyede bir haber yeter.
                if warned.is_none_or(|at| at.elapsed() > FLOOD_NEWS)
                    && let Some((count, line)) = skipped.take()
                {
                    warned = Some(Instant::now());
                    instance.say(LineKind::Warn, format!(
                        "Sunucu çok hızlı satır yazıyor, {count} satır gösterilmedi. Örnek: {line} \
                         Sürerse sunucu takılmış olabilir; logs/latest.log da diski doldurur."
                    ));
                }
                watch.dialog.tick(Instant::now());
                watch.undo = watch.undo.take().and_then(|wait| wait.tick(Instant::now()));
                let command = watch.giving.tick(Instant::now());
                watch.show(command);
                let command = watch.door.tick(Instant::now());
                watch.send_some(command.as_deref());
                let command = watch.hold.as_mut().and_then(|h| h.tick(Instant::now()));
                watch.after_hold(command);
                ask(&mut watch, &stdin, deadline.is_none());
                if watch.tracker.take_changed() {
                    instance.set_players(watch.tracker.players());
                }
                if let Some(meter) = &mut meter
                    && let Some(stats) = meter.read(watch.tracker.tps)
                {
                    instance.measured(stats);
                }
                if !killed && deadline.is_some_and(|d| Instant::now() >= d) {
                    killed = true;
                    instance.say(
                        LineKind::Warn,
                        "Sunucu zamanında kapanmadı, zorla kapatıldı.".into(),
                    );
                    let _ = child.start_kill();
                }
            }
        }
    };
    // Son satırlar çökme nedenini taşır. Alt süreç boruyu açık tutarsa sonsuza dek bekleme.
    let _ = tokio::time::timeout(Duration::from_secs(2), async {
        while let Some((raw, stderr)) = lines.recv().await {
            watch.line(&raw, stderr);
        }
    })
    .await;
    instance.mark_saving_off(false);
    instance.set_players(Vec::new());
    end_state(&watch, status.ok(), deadline.is_some())
}

async fn released(hold: &mut Option<Hold>) {
    match hold {
        Some(hold) => hold.released().await,
        None => std::future::pending().await,
    }
}

fn ask(watch: &mut Watch<'_>, stdin: &mpsc::Sender<String>, open: bool) {
    if !watch.ready || !open {
        return;
    }
    let (now, instance) = (Instant::now(), watch.instance);
    let tracker = &mut watch.tracker;
    tracker.slow_tps = instance.slow_pace();
    watch.quiet.hear(tracker, now);
    tracker.follow(&instance.agent, now);
    // Değişen bloklar canlı geliyorsa dünyayı sık kaydettirmeye gerek yok.
    let quick = instance.near_watched()
        && !instance.agent.tells_blocks()
        && !watch.quiet.is_busy()
        && tracker.quick_save_due(now);
    let quietly = quick && watch.quiet.start(instance, tracker, now);
    tracker.quick_save = quick && !quietly && saves_quietly(instance.folder(), tracker.names());
    for command in tracker.questions(now, instance.watched(), instance.map_watched()) {
        let _ = stdin.try_send(command);
    }
}

/// Harita için yönetim protokolüyle sık kayıt: konsolda ve sohbette görünmez.
#[derive(Default)]
struct QuietSave {
    running: Option<Saving>,
    /// Protokol yok; bu ana kadar yalnız konsol yolu denenir.
    absent_until: Option<Instant>,
}

struct Saving {
    /// Bundan önceki kayıt; olmadıysa sayaç ona döner.
    before: Option<Instant>,
    /// Sonuç ve ne kadar sürdüğü.
    done: oneshot::Receiver<(Option<bool>, Duration)>,
}

impl QuietSave {
    fn is_busy(&self) -> bool {
        self.running.is_some()
    }

    /// `false`: protokol yok.
    fn start(&mut self, instance: &Arc<Instance>, tracker: &mut Tracker, now: Instant) -> bool {
        if self.absent_until.is_some_and(|until| now < until) {
            return false;
        }
        let (send, done) = oneshot::channel();
        let instance = instance.clone();
        tokio::spawn(async move {
            let saved = instance.quiet_save(false).await;
            let _ = send.send((saved, now.elapsed()));
        });
        self.running = Some(Saving {
            before: tracker.quiet_save_began(now),
            done,
        });
        true
    }

    fn hear(&mut self, tracker: &mut Tracker, now: Instant) {
        const AGAIN: Duration = Duration::from_secs(60);
        let Some(running) = &mut self.running else {
            return;
        };
        let (saved, took) = match running.done.try_recv() {
            Err(oneshot::error::TryRecvError::Empty) => return,
            Err(oneshot::error::TryRecvError::Closed) => (None, Duration::ZERO),
            Ok(saved) => saved,
        };
        match saved {
            Some(true) => tracker.quiet_save_ended(took, now),
            // Kayıt kapalı: sıradaki zamanı gelince yine sorulur.
            Some(false) => {}
            None => {
                tracker.quiet_save_failed(running.before);
                self.absent_until = Some(now + AGAIN);
            }
        }
        self.running = None;
    }
}

/// `save-all` kimsenin sohbetine düşmez mi? Oyun, konsoldan yazılan komutun sonucunu çevrimiçi
/// yetkililere de gösterir ("[Server: Saved the game]"); birkaç saniyede bir bu çekilmez.
fn saves_quietly<'a>(folder: &Path, mut online: impl Iterator<Item = &'a str>) -> bool {
    let told = allow::property(folder, "broadcast-console-to-ops");
    if told.is_some_and(|v| v.eq_ignore_ascii_case("false")) {
        return true;
    }
    let ops = match std::fs::read(folder.join("ops.json")) {
        Ok(text) => serde_json::from_slice::<Vec<serde_json::Value>>(&text).ok(),
        Err(e) => (e.kind() == std::io::ErrorKind::NotFound).then(Vec::new),
    };
    // Okunamıyorsa herkes yetkili olabilir.
    let Some(ops) = ops else { return false };
    let is_op = |name: &str| {
        let mut names = ops.iter().filter_map(|op| op.get("name")?.as_str());
        names.any(|op| op.eq_ignore_ascii_case(name))
    };
    !online.any(is_op)
}

fn end_state(watch: &Watch<'_>, status: Option<ExitStatus>, asked: bool) -> State {
    if asked {
        return State::Stopped;
    }
    if watch.eula {
        return State::NeedsEula;
    }
    // Oyun içinden ya da konsoldan `stop` yazılmış.
    if watch.ready && status.is_some_and(|s| s.success()) {
        return State::Stopped;
    }
    let known = watch
        .errors
        .iter()
        .rev()
        .find_map(|l| console::crash_hint(l));
    let reason = match (known, watch.errors.back()) {
        (Some(reason), _) => reason.to_owned(),
        (None, Some(line)) => format!("{} Son hata: {line}", describe(status)),
        (None, None) => describe(status),
    };
    State::Crashed { reason }
}

pub fn describe(status: Option<ExitStatus>) -> String {
    #[cfg(unix)]
    if let Some(signal) = status.and_then(|s| std::os::unix::process::ExitStatusExt::signal(&s)) {
        return format!("Süreç dışarıdan kapatıldı (sinyal {signal}).");
    }
    match status.and_then(|s| s.code()) {
        Some(code) => format!("Sunucu beklenmedik şekilde kapandı (kod {code})."),
        None => "Sunucu beklenmedik şekilde kapandı.".into(),
    }
}

struct Watch<'a> {
    instance: &'a Arc<Instance>,
    reader: console::Reader,
    tracker: Tracker,
    ready: bool,
    eula: bool,
    errors: VecDeque<String>,
    hold: Option<Hold>,
    door: Door,
    giving: Giving,
    undo: Option<Wait>,
    dialog: Dialog,
    /// Kapıdan dönenler ve en son ne zaman duyuruldukları.
    knocks: HashMap<String, Instant>,
    /// Ekrana son yazı yazdırıldığı an; yanıtı kullanıcıya gösterilmez.
    titled: Option<Instant>,
    commands: mpsc::Sender<String>,
    /// Yanıtları bugünküne çevrilecek kadar eski (1.12 ve öncesi).
    old: bool,
    no_flush: bool,
    quiet: QuietSave,
}

impl Watch<'_> {
    fn send(&self, command: &str) {
        // Sığmazsa: `save-on` yanıt gelene kadar yinelenir, ötekiler süre dolunca bırakılır.
        let command = match command {
            "save-all flush" if self.no_flush => "save-all",
            command => command,
        };
        let _ = self.commands.try_send(command.into());
    }

    fn send_some(&self, command: Option<&str>) {
        if let Some(command) = command {
            self.send(command);
        }
    }

    /// Dünyayı değiştiren komut, kullanıcı yazmış gibi konsolda da görünür.
    fn show(&mut self, command: Option<String>) {
        if let Some(command) = command {
            self.tracker.user_typed(Instant::now());
            self.send(&command);
            self.instance.say(LineKind::Command, command);
        }
    }

    fn after_hold(&mut self, command: Option<&str>) {
        self.send_some(command);
        if self.hold.as_ref().is_some_and(Hold::is_done) {
            self.hold = None;
            self.instance.mark_saving_off(false);
        }
    }

    fn line(&mut self, raw: &str, stderr: bool) {
        self.instance.agent.overhear(raw);
        let Some(line) = self.reader.read(raw, stderr) else {
            return;
        };
        // Kullanıcı satırı oyunun yazdığı gibi görür, biz bugünkü biçimiyle okuruz.
        let text = if self.old {
            oldest::modern(&line.text)
        } else {
            line.text.as_str().into()
        };
        let text = text.as_ref();
        self.tracker.saving(text, line.kind);
        if line.kind == LineKind::Info {
            if manage::chatter(text) {
                return;
            }
            match allow::news(text) {
                Some(allow::News::InviteOnly(on)) => self.instance.set_invite_only(on),
                Some(allow::News::List) => self.instance.publish_allowed(),
                None => {}
            }
            // Komutun yanıtı gizlense de yapılan iş geçmişe yazılır.
            match told::read(&line.text, || mcstaff::op_role(self.instance.folder())) {
                Some(Told::Deed(deed)) => self.instance.note(deed),
                Some(Told::Mode { player, mode }) => self.tracker.set_mode(&player, mode),
                None => {}
            }
            if text.starts_with("Replaced a slot on ") {
                self.tracker.forget_bags();
            }
            // Yanıt gizlenmez; panelden verilen geçmişe kimliğiyle ayrıca yazılır.
            let (ours, next) = self.giving.line(&line.text, Instant::now());
            self.show(next);
            if !ours && let Some(deed) = give::told(&line.text) {
                self.instance.note(deed);
            }
            self.undo = (self.undo.take()).and_then(|wait| wait.line(text, Instant::now()));
            if self.instance.rules.heard(self.instance.folder(), text) {
                self.instance.publish_rules();
            }
            // Tanınmayan komut hangisi? Oyun söylemez; önce yazılan sorununkidir.
            let tps = rules::not_a_command(text)
                .then(|| self.tracker.tps_asked())
                .flatten();
            let earlier = |tps| self.dialog.first().is_none_or(|asked| tps < asked);
            if tps.is_some_and(earlier) && self.tracker.swallow(text, Instant::now()) {
                return;
            }
            if self.dialog.line(text) {
                return;
            }
            let (ours, next) = self.door.line(text, Instant::now());
            self.send_some(next.as_deref());
            if ours {
                return;
            }
        }
        if line.kind == LineKind::Info
            && let Some(hold) = &mut self.hold
        {
            let next = hold.line(text, Instant::now());
            self.after_hold(next.command);
            if next.ours {
                return;
            }
        }
        if line.kind == LineKind::Info && self.tracker.swallow(text, Instant::now()) {
            return;
        }
        let titled = |at: Instant| at.elapsed() < Duration::from_secs(5);
        if self.titled.is_some_and(titled) && restart::is_title_reply(text) {
            return;
        }
        self.notice(&line);
        let Parsed {
            kind, who, text, ..
        } = line;
        self.instance.push(Line {
            at_ms: files::now_ms(),
            kind,
            who,
            text,
        });
    }

    /// Oyuncu üst üste denerken her seferinde haber verilmez.
    fn knock(&mut self, name: &str) {
        const AGAIN: Duration = Duration::from_secs(30);
        self.knocks.retain(|_, at| at.elapsed() < AGAIN);
        if !self.knocks.contains_key(name) {
            self.knocks.insert(name.into(), Instant::now());
            self.instance.send(Event::Knock {
                server: self.instance.id.clone(),
                name: name.into(),
            });
        }
    }

    fn notice(&mut self, line: &Parsed) {
        if line.kind == LineKind::Error || !line.logged {
            // Yığın izinin "at ..." satırları neden sayılmaz.
            if !line.text.starts_with(char::is_whitespace) && line.kind != LineKind::Info {
                self.errors.push_back(line.text.clone());
                if self.errors.len() > 50 {
                    self.errors.pop_front();
                }
            }
            return;
        }
        // Paper, dolu portu uyarı olarak yazar.
        if line.kind == LineKind::Warn && line.text.contains("FAILED TO BIND TO PORT") {
            self.errors.push_back(line.text.clone());
        }
        if line.kind == LineKind::Chat || line.system {
            return;
        }
        if let Some(name) = allow::knock(&line.text) {
            self.knock(name);
        }
        match console::news(&line.text) {
            Some(News::Ready) => {
                self.ready = true;
                self.instance.became_ready();
            }
            Some(News::EulaNeeded) => self.eula = true,
            Some(News::Uuid { name, uuid }) => self.tracker.uuid(name, uuid),
            Some(News::Joined(name)) => self.tracker.joined(name, files::now_ms()),
            Some(News::Left(name)) => self.tracker.left(name),
            None => {}
        }
    }
}

pub async fn read_lines(
    pipe: impl AsyncRead + Unpin,
    stderr: bool,
    send: mpsc::Sender<(String, bool)>,
    skipped: Arc<Skipped>,
) {
    /// Satır sonu hiç gelmezse bellek dolmasın.
    const LONGEST: u64 = 1 << 20;
    let mut gate = Gate::new(skipped);
    let mut pipe = BufReader::with_capacity(1 << 16, pipe);
    let mut buffer = Vec::new();
    while let Ok(1..) = (&mut pipe)
        .take(LONGEST)
        .read_until(b'\n', &mut buffer)
        .await
    {
        if !gate.passes(&buffer, Instant::now()) {
            buffer.clear();
            if let Some(pause) = gate.pause(Instant::now()) {
                tokio::time::sleep(pause).await;
            }
            continue;
        }
        let line = String::from_utf8_lossy(&buffer).into_owned();
        buffer.clear();
        if send.send((line, stderr)).await.is_err() {
            break;
        }
    }
}

pub struct Meter {
    system: System,
    pid: u32,
    cores: f64,
    /// Son okumanın anı ve o ana kadar harcanan işlemci süresi (ms).
    last: Option<(Instant, u64)>,
}

impl Meter {
    pub fn new(pid: u32) -> Option<Self> {
        Some(Self {
            system: System::new().ok()?,
            pid,
            cores: std::thread::available_parallelism().map_or(1.0, |n| n.get() as f64),
            last: None,
        })
    }

    /// İki saniyede bir. İlk okuma yalnızca başlangıç noktasıdır, yüzde vermez.
    pub fn read(&mut self, tps: Option<f32>) -> Option<Stats> {
        if (self.last).is_some_and(|(at, _)| at.elapsed() < Duration::from_secs(2)) {
            return None;
        }
        refresh(&mut self.system, self.pid);
        let process = self.system.process(Pid::from_u32(self.pid))?;
        let (now, spent) = (Instant::now(), process.accumulated_cpu_time());
        let (before, spent_before) = self.last.replace((now, spent))?;
        let elapsed = now.duration_since(before).as_secs_f64() * 1000.0;
        let share = spent.saturating_sub(spent_before) as f64 / elapsed / self.cores;
        Some(Stats {
            cpu: (share * 100.0).clamp(0.0, 100.0) as f32,
            memory_mb: (process.memory() / (1024 * 1024)) as u32,
            tps,
            fps: None,
        })
    }
}
