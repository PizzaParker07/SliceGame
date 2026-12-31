//! Panelden eşya vermek. Oyunun `give` komutu yazılır, sonucu yanıt satırından bilinir.
//!
//! Envanteri dolu oyuncunun eşyası ayağının dibine düşer; oyun bunu söylemez, yanıt aynıdır.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use slice_proto::{Deed, DeedKind, Game, Reply, ServerId, Software, State};
use tokio::sync::oneshot;

use crate::{
    Result, console, deeds,
    itemlist::{self, old_items},
    process::Input,
    service::Service,
    software::numbers,
};

const PATIENCE: Duration = Duration::from_secs(8);
/// 1.13'ten önce tek komutla en çok bu kadar verilir.
const OLD_MOST: u32 = 64;
const MOST: u32 = 6400;

/// Komutun sayıdan önceki ve sonraki parçası.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Order {
    pub player: String,
    before: String,
    after: String,
    /// Tek komutla verilebilen.
    most: u32,
    count: u32,
}

impl Order {
    /// Paper'da eklenti `/give`'i kendininkiyle değiştirebilir; oyununkisi istenir.
    pub fn games_own(mut self) -> Self {
        self.before = format!("minecraft:{}", self.before);
        self
    }

    /// Adlar burada denetlenir: komuta başka hiçbir şey yazılmaz.
    pub fn new(version: &str, player: &str, item: &str, count: u32) -> Result<Self> {
        if !console::valid_name(player) {
            return Err("Oyuncu adı 1 ile 16 harf, rakam ya da alt çizgi olmalı.".into());
        }
        if !itemlist::valid_id(item) {
            return Err("Eşyanın kimliği geçersiz.".into());
        }
        if !(1..=MOST).contains(&count) {
            return Err(format!("Adet 1 ile {MOST} arasında olmalı."));
        }
        let mut order = Self {
            player: player.into(),
            before: format!("give {player} {item} "),
            after: String::new(),
            most: MOST,
            count,
        };
        if !itemlist::is_old(version) {
            return Ok(order);
        }
        order.most = OLD_MOST;
        let named = numbers(version).is_some_and(|v| v[1] >= 7);
        let Some(path) = item.strip_prefix("minecraft:") else {
            if !named {
                return Err("Bu sürümde mod eşyaları buradan verilemiyor.".into());
            }
            return Ok(order);
        };
        let old = old_items(version).into_iter().find(|old| old.id == path);
        let old = old.ok_or("Bu eşya bu Minecraft sürümünde yok.")?;
        order.before = if named {
            format!("give {player} minecraft:{} ", old.name)
        } else {
            format!("give {player} {} ", old.number)
        };
        if old.data > 0 {
            order.after = format!(" {}", old.data);
        }
        Ok(order)
    }
}

/// Oyunun yanıtı, bütün sürümlerin sözleriyle.
#[derive(Debug, PartialEq, Eq)]
enum Said<'a> {
    Gave {
        count: Option<u32>,
        item: &'a str,
        player: &'a str,
    },
    NoPlayer,
    NoItem,
    /// Bir seferde en çok bu kadar.
    TooMany(Option<u32>),
}

fn said(text: &str) -> Option<Said<'_>> {
    fn bare(item: &str) -> &str {
        let inside = item.strip_prefix('[').and_then(|t| t.strip_suffix(']'));
        inside.unwrap_or(item)
    }
    if let Some((what, player)) = (text.strip_prefix("Gave ")).and_then(|t| t.rsplit_once(" to "))
        && let Some((count, item)) = what.split_once(' ')
        && let Ok(count) = count.parse()
    {
        return console::valid_name(player).then(|| Said::Gave {
            count: Some(count),
            item: bare(item),
            player,
        });
    }
    if let Some((what, player)) = (text.strip_prefix("Given ")).and_then(|t| t.rsplit_once(" to "))
        && let Some((item, count)) = what.rsplit_once(" * ")
        && let Ok(count) = count.parse()
    {
        // 1.3 – 1.6 araya "(ID 5)" yazar.
        let item = item.split_once(" (ID ").map_or(item, |(item, _)| item);
        return console::valid_name(player).then(|| Said::Gave {
            count: Some(count),
            item: bare(item),
            player,
        });
    }
    let plain = text.strip_prefix("CONSOLE: ").unwrap_or(text);
    if let Some((player, item)) = plain
        .strip_prefix("Giving ")
        .and_then(|t| t.split_once(" some "))
    {
        return console::valid_name(player).then_some(Said::Gave {
            count: None,
            item,
            player,
        });
    }
    let no_player = text == "No player was found"
        || text == "That player does not exist"
        || text == "That player cannot be found"
        || text.starts_with("Can't find user ")
        || (text.starts_with("Player '") && text.ends_with("' cannot be found"));
    if no_player {
        return Some(Said::NoPlayer);
    }
    if text.starts_with("Unknown item '")
        || text.starts_with("There is no such item with ")
        || text.starts_with("There's no item with id ")
    {
        return Some(Said::NoItem);
    }
    let many = text.strip_prefix("Can't give more than ")?;
    let most = many.split(' ').next().and_then(|n| n.parse().ok());
    Some(Said::TooMany(most))
}

/// Oyundan ya da konsoldan verilen: `[Ali: Gave 5 [Stone] to Veli]`. Kimliği yazmaz, adı yazılır.
pub fn told(text: &str) -> Option<Deed> {
    let inside = text.strip_prefix('[').and_then(|t| t.strip_suffix(']'));
    let by = inside.and_then(|t| t.split_once(": "));
    let (by, text) = match by {
        Some((by, said)) if !by.contains(' ') => (Some(by), said),
        _ => (None, text),
    };
    let Said::Gave {
        count,
        item,
        player,
    } = said(text)?
    else {
        return None;
    };
    let by = by.filter(|by| console::valid_name(by) && !["Server", "Rcon"].contains(by));
    Some(Deed {
        by: by.map(str::to_owned),
        note: Some(count.map_or_else(|| item.to_owned(), |count| format!("{count} {item}"))),
        ..deeds::new(DeedKind::Give, player)
    })
}

struct Want {
    order: Order,
    done: u32,
    /// Son komutla istenen.
    asking: u32,
    asked: Instant,
    reply: oneshot::Sender<(u32, Result<()>)>,
}

/// Sıradaki verme işleri; yanıtlar karışmasın diye tek tek.
#[derive(Default)]
pub struct Giving {
    wants: VecDeque<Want>,
}

impl Giving {
    /// Yazılacak komut, sıra boşsa.
    pub fn ask(
        &mut self,
        order: Order,
        reply: oneshot::Sender<(u32, Result<()>)>,
        now: Instant,
    ) -> Option<String> {
        self.wants.push_back(Want {
            order,
            done: 0,
            asking: 0,
            asked: now,
            reply,
        });
        (self.wants.len() == 1).then(|| self.next(now)).flatten()
    }

    fn next(&mut self, now: Instant) -> Option<String> {
        let want = self.wants.front_mut()?;
        let order = &want.order;
        want.asking = (order.count - want.done).min(order.most);
        want.asked = now;
        Some(format!("{}{}{}", order.before, want.asking, order.after))
    }

    fn finish(&mut self, result: Result<()>, now: Instant) -> Option<String> {
        if let Some(want) = self.wants.pop_front() {
            let _ = want.reply.send((want.done, result));
        }
        self.next(now)
    }

    /// Satır bizim komutumuzun yanıtıysa `true` ve varsa sıradaki komut.
    pub fn line(&mut self, text: &str, now: Instant) -> (bool, Option<String>) {
        let Some(want) = self.wants.front_mut() else {
            return (false, None);
        };
        let result = match said(text) {
            Some(Said::Gave { count, player, .. }) => {
                let ours = player.eq_ignore_ascii_case(&want.order.player)
                    && count.is_none_or(|count| count == want.asking);
                if !ours {
                    return (false, None);
                }
                want.done += want.asking;
                if want.done < want.order.count {
                    return (true, self.next(now));
                }
                Ok(())
            }
            Some(Said::NoPlayer) => Err("Oyuncu oyunda değil.".into()),
            Some(Said::NoItem) => {
                Err("Sunucuda böyle bir eşya yok. Modu kapalı ya da silinmiş olabilir.".into())
            }
            Some(Said::TooMany(Some(most))) => {
                Err(format!("Bu eşyadan bir seferde en çok {most} verilebilir."))
            }
            Some(Said::TooMany(None)) => Err("Bir seferde bu kadar verilemez.".into()),
            None => return (false, None),
        };
        (true, self.finish(result, now))
    }

    pub fn tick(&mut self, now: Instant) -> Option<String> {
        let late = |want: &Want| now.duration_since(want.asked) > PATIENCE;
        if !self.wants.front().is_some_and(late) {
            return None;
        }
        let text = "Sunucu eşyayı verdiğini söylemedi. Oyuncuda olup olmadığına bakın.";
        self.finish(Err(text.into()), now)
    }
}

impl Service {
    pub(crate) async fn give(
        &self,
        server: &ServerId,
        player: &str,
        item: &str,
        count: u32,
    ) -> Result<Reply> {
        let instance = self.instance(server)?;
        let (input, name, id) = {
            let data = instance.lock();
            if !matches!(data.state, State::Running { .. }) {
                return Err("Eşya vermek için sunucu açık olmalı.".into());
            }
            let found = data
                .players
                .iter()
                .find(|p| p.name.eq_ignore_ascii_case(player) || p.uuid.as_deref() == Some(player));
            let found = found.ok_or("Oyuncu oyunda değil.")?;
            let id = found.uuid.clone().unwrap_or_default();
            let input = data.input.clone().ok_or("Sunucu kapalı.")?;
            (input, found.name.clone(), id)
        };
        let note = |given: u32, player: &str, name: Option<String>| {
            if given > 0 {
                instance.note(Deed {
                    name,
                    note: Some(format!("{given} {item}")),
                    ..deeds::new(DeedKind::Give, player)
                });
            }
        };
        if instance.game == Game::Rust {
            let command = rust_command(&id, item, count)?;
            let answer = self.ask_rust(server, command).await?;
            rust_said(&answer)?;
            note(count, &id, Some(name));
            return Ok(Reply::Done);
        }
        let version = instance.version().ok_or("Önce sunucu kurulmalı.")?;
        let mut order = Order::new(&version, &name, item, count)?;
        if instance.lock().record.software == Software::Paper {
            order = order.games_own();
        }
        let (reply, answer) = oneshot::channel();
        (input.try_send(Input::Give { order, reply })).map_err(|_| "Sunucu komutları okumuyor.")?;
        let (given, result) = answer.await.map_err(|_| "Sunucu kapandı.")?;
        note(given, &name, None);
        match result {
            Err(why) if given > 0 => Err(format!("Yalnızca {given} tane verildi. {why}")),
            result => result.map(|()| Reply::Done),
        }
    }
}

fn rust_command(player: &str, item: &str, count: u32) -> Result<String> {
    if player.len() != 17 || !player.bytes().all(|b| b.is_ascii_digit()) {
        return Err("Oyuncunun Steam numarası geçersiz.".into());
    }
    if !itemlist::valid_short(item) {
        return Err("Eşyanın adı geçersiz.".into());
    }
    if !(1..=MOST).contains(&count) {
        return Err(format!("Adet 1 ile {MOST} arasında olmalı."));
    }
    Ok(format!("inventory.giveto {player} {item} {count}"))
}

/// Oyunun kodundaki üç ret; verince başka bir şey yazar ya da hiçbir şey yazmaz.
fn rust_said(answer: &str) -> Result<()> {
    if answer.contains("Couldn't find player!") {
        return Err("Oyuncu oyunda değil.".into());
    }
    if answer.contains("Invalid Item!") {
        return Err("Sunucuda böyle bir eşya yok.".into());
    }
    if answer.contains("Couldn't give item") {
        return Err("Verilemedi: oyuncunun envanteri dolu olabilir.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_fit_the_version() {
        let line = |version, item| {
            let order = Order::new(version, "Ali", item, 5)?;
            Giving::default()
                .ask(order, oneshot::channel().0, Instant::now())
                .ok_or_else(String::new)
        };
        for (version, item, wanted) in [
            (
                "26.3",
                "create:cogwheel/big",
                "give Ali create:cogwheel/big 5",
            ),
            (
                "1.13.2",
                "minecraft:granite",
                "give Ali minecraft:granite 5",
            ),
            (
                "1.12.2",
                "minecraft:granite",
                "give Ali minecraft:stone 5 1",
            ),
            ("1.12.2", "eski:gear", "give Ali eski:gear 5"),
            ("1.7.10", "minecraft:stone", "give Ali minecraft:stone 5"),
            ("1.6.4", "minecraft:charcoal", "give Ali 263 5 1"),
            ("1.2.5", "minecraft:stone", "give Ali 1 5"),
        ] {
            assert_eq!(line(version, item).as_deref(), Ok(wanted), "{version}");
        }
        assert!(line("1.7.10", "minecraft:granite").is_err());
        assert!(line("1.6.4", "eski:gear").is_err());
        assert!(Order::new("26.3", "Ali Veli", "minecraft:stone", 1).is_err());
        assert!(Order::new("26.3", "@a", "minecraft:stone", 1).is_err());
    }

    #[test]
    fn every_versions_answer_is_known() {
        let gave = |count, item, player| {
            Some(Said::Gave {
                count,
                item,
                player,
            })
        };
        for (text, wanted) in [
            ("Gave 64 [Oak Log] to Ali", gave(Some(64), "Oak Log", "Ali")),
            (
                "Gave 1 [Tahta to Ev] to Ali",
                gave(Some(1), "Tahta to Ev", "Ali"),
            ),
            ("Given [Stone] * 5 to Ali", gave(Some(5), "Stone", "Ali")),
            (
                "Given Stone (ID 1) * 5 to Ali",
                gave(Some(5), "Stone", "Ali"),
            ),
            ("Giving Ali some 1", gave(None, "1", "Ali")),
            ("No player was found", Some(Said::NoPlayer)),
            ("Player 'Ali' cannot be found", Some(Said::NoPlayer)),
            ("Unknown item 'a:b'", Some(Said::NoItem)),
            ("There is no such item with name a:b", Some(Said::NoItem)),
            (
                "Can't give more than 100 of [Saddle]",
                Some(Said::TooMany(Some(100))),
            ),
            ("Gave Ali a hug", None),
            ("Ali joined the game", None),
        ] {
            assert_eq!(said(text), wanted, "{text}");
        }
        let deed = told("[Veli: Gave 3 [Stone] to Ali]").unwrap();
        assert_eq!(
            (
                deed.player.as_str(),
                deed.by.as_deref(),
                deed.note.as_deref()
            ),
            ("Ali", Some("Veli"), Some("3 Stone"))
        );
        assert_eq!(told("No player was found"), None);
    }

    #[test]
    fn big_gifts_go_in_parts_and_in_turn() {
        let now = Instant::now();
        let mut giving = Giving::default();
        let (send, mut first) = oneshot::channel();
        let order = Order::new("1.12.2", "Ali", "minecraft:stone", 100).unwrap();
        let line = giving.ask(order, send, now);
        assert_eq!(line.as_deref(), Some("give Ali minecraft:stone 64"));
        let (send, mut second) = oneshot::channel();
        let order = Order::new("1.12.2", "Veli", "minecraft:stone", 1).unwrap();
        assert_eq!(giving.ask(order, send, now), None);

        assert_eq!(
            giving.line("Given [Stone] * 64 to Can", now),
            (false, None),
            "başkasına verilen bizim değil"
        );
        let next = giving.line("Given [Stone] * 64 to Ali", now);
        assert_eq!(next, (true, Some("give Ali minecraft:stone 36".into())));
        let next = giving.line("Player 'Ali' cannot be found", now);
        assert_eq!(next, (true, Some("give Veli minecraft:stone 1".into())));
        let (given, result) = first.try_recv().unwrap();
        assert_eq!((given, result.is_err()), (64, true));
        assert_eq!(giving.tick(now), None);
        assert_eq!(giving.tick(now + PATIENCE * 2), None);
        let (given, result) = second.try_recv().unwrap();
        assert_eq!((given, result.is_err()), (0, true));
    }
}
