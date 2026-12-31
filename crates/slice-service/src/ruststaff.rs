//! Rust sunucusunun yetkilileri. Oyunda listeyi söyleyen bir komut yok; açıkken `server.writecfg`
//! yazdırılıp `cfg/users.cfg` okunur, kapalıyken dosya doğrudan değiştirilir.

use std::{fs, path::PathBuf};

use slice_proto::{DeedKind, Reply, Role, ServerId, Staff, State};

use crate::{
    Result,
    facepunch::check_player,
    files,
    process::Running,
    rustmaps::data_folder,
    rusttrack::{quoted, steam_id},
    service::{Instance, Service, not_restoring},
};

fn file(instance: &Instance) -> PathBuf {
    data_folder(instance.folder()).join("cfg/users.cfg")
}

fn word(role: Role) -> &'static str {
    match role {
        Role::Owner => "ownerid",
        Role::Moderator => "moderatorid",
    }
}

/// `ownerid 7656... "ad" "neden"`
fn read_line(line: &str) -> Option<Staff> {
    let (command, rest) = line.trim().split_once(' ')?;
    let role = [Role::Owner, Role::Moderator]
        .into_iter()
        .find(|role| word(*role) == command)?;
    let (id, rest) = rest.split_once(' ').unwrap_or((rest, ""));
    let name = rest.split('"').nth(1).filter(|name| !name.is_empty());
    Some(Staff {
        player: Some(id).filter(|id| steam_id(id))?.to_owned(),
        name: name.map(str::to_owned),
        role,
        waits: false,
    })
}

fn read(text: &str) -> Vec<Staff> {
    text.lines().filter_map(read_line).collect()
}

/// Oyuncunun satırını değiştirir ya da kaldırır; tanımadığı satırlara dokunmaz.
fn change(text: &str, player: &str, name: &str, role: Option<Role>) -> String {
    let others = text.lines().filter(|line| {
        let theirs = read_line(line).is_some_and(|staff| staff.player == player);
        !theirs && !line.trim().is_empty()
    });
    let own = role.map(|role| format!("{} {player} {} \"\"", word(role), quoted(name)));
    let lines = others.map(str::to_owned).chain(own);
    lines.map(|line| line + "\n").collect()
}

impl Service {
    pub(crate) fn is_open(instance: &Instance) -> Result<bool> {
        let data = instance.lock();
        not_restoring(&data)?;
        match data.state {
            State::Running { .. } => Ok(true),
            State::Starting { .. } => Err("Sunucu açılıyor. Açılınca yeniden deneyin.".into()),
            State::Stopping => Err("Sunucu kapanıyor. Kapanınca yeniden deneyin.".into()),
            _ if data.orphan.is_some_and(Running::alive) => {
                Err("Sunucu arkada denetimsiz açık. Önce yeniden başlatın.".into())
            }
            _ => Ok(false),
        }
    }

    pub(crate) async fn staff(&self, server: &ServerId) -> Result<Reply> {
        let instance = self.rust_only(server)?;
        if matches!(instance.lock().state, State::Running { .. }) {
            // Konsoldan elle eklenen de görünsün.
            let _ = self.ask_rust(server, "server.writecfg".into()).await;
        }
        Ok(Reply::Staff {
            staff: read(&files::read_or_empty(&file(&instance))?),
        })
    }

    pub(crate) async fn set_staff(
        &self,
        server: &ServerId,
        player: &str,
        name: Option<&str>,
        role: Option<Role>,
    ) -> Result<Reply> {
        let instance = self.rust_only(server)?;
        check_player(player)?;
        let file = file(&instance);
        let known = read(&files::read_or_empty(&file)?);
        let known = known.into_iter().find(|staff| staff.player == player);
        let before = known.as_ref().map(|staff| staff.role);
        let name = {
            let data = instance.lock();
            let playing = data
                .players
                .iter()
                .find(|p| p.uuid.as_deref() == Some(player));
            let given = name.map(str::trim).filter(|name| !name.is_empty());
            (given.map(str::to_owned))
                .or_else(|| Some(playing?.name.clone()))
                .or_else(|| known?.name)
                .unwrap_or_default()
        };
        let note = || {
            if before != role {
                let kind = role.map_or(DeedKind::Demote, |_| DeedKind::Promote);
                let role = role.or(before);
                instance.note_rust(kind, player, &name, role, None);
            }
            Ok(Reply::Done)
        };
        if !Self::is_open(&instance)? {
            let folder = file.parent().ok_or("Yetkili dosyasının yeri bilinmiyor.")?;
            fs::create_dir_all(folder).map_err(|e| format!("cfg klasörü açılamadı: {e}"))?;
            let text = change(&files::read_or_empty(&file)?, player, &name, role);
            files::write_atomic(&file, text.as_bytes())?;
            return note();
        }
        // Yeni ad da yazılsın diye önce eskisi kaldırılır; olmayanı kaldırmak zararsızdır.
        for command in ["removeowner", "removemoderator"] {
            self.ask_rust(server, format!("{command} {player}")).await?;
        }
        if let Some(role) = role {
            let command = format!("{} {player} {} \"\"", word(role), quoted(&name));
            self.ask_rust(server, command).await?;
        }
        self.ask_rust(server, "server.writecfg".into()).await?;
        // Oyunun yanıtına değil, yazdığına bakılır.
        let now = read(&files::read_or_empty(&file)?);
        let now = now.iter().find(|staff| staff.player == player);
        if now.map(|staff| staff.role) != role {
            return Err("Sunucu yetkiyi değiştirmedi.".into());
        }
        note()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALI: &str = "76561198000000001";
    const CAN: &str = "76561198000000002";

    /// Gerçek sunucunun yazdığı dosya, 2638.
    #[test]
    fn the_games_own_file_is_read_and_changed() {
        let text = format!("ownerid {ALI} \"Ali\" \"sahip\"\nmoderatorid {CAN} \"Can\" \"x\"\n");
        let staff = read(&text);
        assert_eq!(
            (staff[0].role, staff[1].role),
            (Role::Owner, Role::Moderator)
        );
        assert_eq!(staff[0].name.as_deref(), Some("Ali"));

        let text = change(&text, CAN, "C\"an", Some(Role::Owner));
        assert_eq!(
            text,
            format!("ownerid {ALI} \"Ali\" \"sahip\"\nownerid {CAN} \"C'an\" \"\"\n")
        );
        let text = change(&(text + "baska bir satır\n"), ALI, "", None);
        assert_eq!(
            text,
            format!("ownerid {CAN} \"C'an\" \"\"\nbaska bir satır\n")
        );
        assert_eq!(
            read(&change("", ALI, "", Some(Role::Moderator)))[0].name,
            None
        );
    }
}
