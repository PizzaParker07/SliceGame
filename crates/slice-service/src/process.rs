//! Tek bir oyun sunucusu sürecini baştan sona yönetir.

use std::{
    collections::VecDeque,
    path::Path,
    process::{ExitStatus, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use slice_proto::{Event, Item, Line, LineKind, State, Stats};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader},
    process::Command,
    sync::{mpsc, oneshot},
};

use crate::{
    Result,
    console::{self, News, Parsed},
    files,
    service::Instance,
    track::Tracker,
};

pub enum Input {
    Console(String),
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

    pub fn alive(self) -> bool {
        system_with(self.pid)
            .as_ref()
            .and_then(|system| system.process(Pid::from_u32(self.pid)))
            .is_some_and(|p| {
                p.start_time() == self.started && p.status() != sysinfo::ProcessStatus::Zombie
            })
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

/// Süreci başlatır. Servise gelen Ctrl+C oyuna ulaşmasın diye ayrı gruptadır.
pub fn spawn(java: &Path, folder: &Path, memory_mb: u32) -> Result<tokio::process::Child> {
    let mut command = Command::new(java);
    command
        .arg(format!("-Xms{}M", memory_mb.min(512)))
        .arg(format!("-Xmx{memory_mb}M"))
        .args([
            "-Dfile.encoding=UTF-8",
            "-Dstdin.encoding=UTF-8",
            "-Dstdout.encoding=UTF-8",
            "-Dstderr.encoding=UTF-8",
            "-Dterminal.jline=false",
            "-Dterminal.ansi=false",
            "-jar",
            crate::service::JAR,
            "--nogui",
        ])
        .current_dir(folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    command.process_group(0);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000 | 0x0000_0200); // + CREATE_NEW_PROCESS_GROUP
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
    if let Some(out) = child.stdout.take() {
        tokio::spawn(read_lines(out, false, send_line.clone()));
    }
    if let Some(err) = child.stderr.take() {
        tokio::spawn(read_lines(err, true, send_line.clone()));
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

    let mut watch = Watch {
        instance,
        reader: console::Reader::default(),
        tracker: Tracker::default(),
        ready: false,
        eula: false,
        errors: VecDeque::new(),
    };
    let mut meter = pid.and_then(Meter::new);
    let mut tick = tokio::time::interval(Duration::from_millis(500));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut deadline: Option<Instant> = None;
    let mut killed = false;

    let status = loop {
        tokio::select! {
            status = child.wait() => break status,
            Some((raw, stderr)) = lines.recv() => watch.line(&raw, stderr),
            Some(message) = input.recv() => match message {
                Input::Console(line) => {
                    watch.tracker.user_typed(Instant::now());
                    if stdin.try_send(line.clone()).is_ok() {
                        instance.say(LineKind::Command, line);
                    } else {
                        let text = "Sunucu komutları okumuyor, komut iletilemedi.";
                        instance.say(LineKind::Warn, text.into());
                    }
                }
                Input::Stop => if deadline.is_none() {
                    // Yer yoksa süre dolunca zorla kapatılır.
                    let _ = stdin.try_send("stop".into());
                    deadline = Some(Instant::now() + stop_after);
                },
                Input::Inventory { player, reply } => {
                    watch.tracker.want_inventory(player, reply);
                    ask(&mut watch.tracker, instance, &stdin, watch.ready && deadline.is_none());
                }
            },
            _ = tick.tick() => {
                ask(&mut watch.tracker, instance, &stdin, watch.ready && deadline.is_none());
                if watch.tracker.take_changed() {
                    instance.set_players(watch.tracker.players());
                }
                if let Some(meter) = &mut meter
                    && let Some(stats) = meter.read(watch.tracker.tps)
                {
                    instance.send(Event::Stats { server: instance.id.clone(), stats });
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
    instance.set_players(Vec::new());
    end_state(&watch, status.ok(), deadline.is_some())
}

fn ask(tracker: &mut Tracker, instance: &Instance, stdin: &mpsc::Sender<String>, allowed: bool) {
    if !allowed {
        return;
    }
    for command in tracker.questions(Instant::now(), instance.watched(), instance.map_watched()) {
        let _ = stdin.try_send(command);
    }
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

fn describe(status: Option<ExitStatus>) -> String {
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
}

impl Watch<'_> {
    fn line(&mut self, raw: &str, stderr: bool) {
        let Some(line) = self.reader.read(raw, stderr) else {
            return;
        };
        self.tracker.saving(&line.text, line.kind);
        if line.kind == LineKind::Info && self.tracker.swallow(&line.text, Instant::now()) {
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

async fn read_lines(
    pipe: impl AsyncRead + Unpin,
    stderr: bool,
    send: mpsc::Sender<(String, bool)>,
) {
    let mut pipe = BufReader::new(pipe);
    let mut buffer = Vec::new();
    while let Ok(1..) = pipe.read_until(b'\n', &mut buffer).await {
        let line = String::from_utf8_lossy(&buffer).into_owned();
        buffer.clear();
        if send.send((line, stderr)).await.is_err() {
            break;
        }
    }
}

struct Meter {
    system: System,
    pid: u32,
    cores: f64,
    /// Son okumanın anı ve o ana kadar harcanan işlemci süresi (ms).
    last: Option<(Instant, u64)>,
}

impl Meter {
    fn new(pid: u32) -> Option<Self> {
        Some(Self {
            system: System::new().ok()?,
            pid,
            cores: std::thread::available_parallelism().map_or(1.0, |n| n.get() as f64),
            last: None,
        })
    }

    /// İki saniyede bir. İlk okuma yalnızca başlangıç noktasıdır, yüzde vermez.
    fn read(&mut self, tps: Option<f32>) -> Option<Stats> {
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
        })
    }
}
