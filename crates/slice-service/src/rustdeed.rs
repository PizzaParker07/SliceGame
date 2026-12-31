//! Rust'ta panelden yapılan işlemlerin geçmişe yazılması. Oyun içinden yapılanlar yazılmaz:
//! sunucunun o satırları gerçek oyuncuyla görülmedi.

use slice_proto::{Deed, DeedKind, Role};

use crate::{deeds, service::Instance};

impl Instance {
    /// `player`: SteamID64. `name` boşsa oyundaki adı, o da yoksa eski işlemlerdeki.
    pub fn note_rust(
        &self,
        kind: DeedKind,
        player: &str,
        name: &str,
        role: Option<Role>,
        note: Option<&str>,
    ) {
        let playing = {
            let data = self.lock();
            let mut players = data.players.iter();
            players
                .find(|p| p.uuid.as_deref() == Some(player))
                .map(|p| p.name.clone())
        };
        let earlier = || {
            let mut deeds = deeds::list(self.folder()).into_iter().rev();
            deeds.find_map(|deed| deed.name.filter(|_| deed.player == player))
        };
        let note = note.map(str::trim).filter(|note| !note.is_empty());
        self.note(Deed {
            name: (Some(name.to_owned()).into_iter())
                .chain(playing)
                .find(|name| !name.is_empty())
                .or_else(earlier),
            role,
            note: note.map(str::to_owned),
            ..deeds::new(kind, player)
        });
    }
}
