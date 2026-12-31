//! Dosya sayfası: sunucunun klasörünü gezmek ve değiştirmek. Yol kuralları `filepath.rs`'te,
//! metin `filetext.rs`'te, çöp `filetrash.rs`'tedir.

use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::UNIX_EPOCH,
};

use sha2::{Digest, Sha256};
use slice_proto::{Ask, FileItem, Game, Reply, State};

use crate::{
    Result, backup,
    filepath::{self, MAX_TEXT, find, free, good_name, hidden, locked, locked_inside},
    files, filetext, filetrash,
    process::Running,
    service::{Data, Instance, Service},
    work::{not_busy, refuse_link},
};

/// Bir klasörden gönderilen en çok satır.
const ROWS: usize = 5000;
const FOUND: usize = 200;
/// Aramada bakılan en çok dosya.
const LOOK: usize = 100_000;
const ENTRIES: usize = 200_000;
const STAGED: &str = "slice-gelen-";

/// Oyun dosyaları kullanıyor olabilir mi?
fn is_open(data: &Data) -> bool {
    matches!(
        data.state,
        State::Running { .. } | State::Starting { .. } | State::Stopping
    ) || data.orphan.is_some_and(Running::alive)
}

/// Şu an dosya değiştirilebilir mi, sunucu açık mı?
fn may_write(instance: &Instance) -> Result<bool> {
    let data = instance.lock();
    not_busy(&data)?;
    if matches!(data.state, State::Installing { .. }) {
        return Err("Kurulum sürüyor. Bitmesini bekleyin.".into());
    }
    Ok(is_open(&data))
}

fn parts(path: &str) -> Vec<&str> {
    path.split('/').filter(|part| !part.is_empty()).collect()
}

fn join(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_owned()
    } else {
        format!("{folder}/{name}")
    }
}

fn refuse(why: Option<&'static str>) -> Result<()> {
    why.map_or(Ok(()), |why| Err(why.into()))
}

fn item(root: &Path, folder: &str, entry: &fs::DirEntry, open: bool) -> Option<FileItem> {
    let name = entry.file_name();
    let name = name.to_string_lossy();
    let path = join(folder, &name);
    let parts = parts(&path);
    if hidden(&parts) {
        return None;
    }
    // Bağın kendisine bakılır, gittiği yere değil.
    let data = entry.metadata().ok()?;
    let link = entry.file_type().ok()?.is_symlink();
    let changed = data.modified().ok()?.duration_since(UNIX_EPOCH).ok();
    let locked = if link {
        Some("Başka bir yere giden bağ, buradan açılmaz.")
    } else if good_name(&name).is_err() || entry.file_name().to_str().is_none() {
        Some("Adındaki harfler yüzünden buradan açılamaz.")
    } else {
        locked(root, &parts, open)
    };
    Some(FileItem {
        folder: data.is_dir(),
        bytes: if data.is_dir() { 0 } else { data.len() },
        changed_ms: changed.map(|time| time.as_millis() as u64),
        text: data.is_file() && filepath::may_be_text(&name, data.len()),
        locked: locked.map(str::to_owned),
        path,
    })
}

fn list(root: &Path, folder: &str, open: bool, rust: bool) -> Result<Reply> {
    let full = find(root, folder)?;
    let entries = fs::read_dir(&full).map_err(|e| format!("Klasör okunamadı: {e}"))?;
    // Rust'ın bağları ortak oyun dosyalarına gider.
    let shared =
        |entry: &fs::DirEntry| rust && entry.file_type().is_ok_and(|kind| kind.is_symlink());
    let mut files: Vec<_> = entries
        .flatten()
        .filter(|entry| !shared(entry))
        .filter_map(|entry| item(root, folder, &entry, open))
        .collect();
    files.sort_by_cached_key(|file| (!file.folder, file.path.to_lowercase()));
    let more = files.len() > ROWS;
    files.truncate(ROWS);
    Ok(Reply::Files {
        folder: folder.to_owned(),
        files,
        more,
    })
}

/// Türkçe `İ` ve `I`, `i` ile bulunur.
fn plain(text: &str) -> String {
    let text = text.to_lowercase().replace('\u{307}', "");
    text.replace('ı', "i")
}

fn search(root: &Path, text: &str, open: bool) -> Result<Reply> {
    let wanted = plain(text.trim());
    if wanted.is_empty() {
        return Err("Aranacak bir ad yazın.".into());
    }
    let mut files = Vec::new();
    let mut folders = std::collections::VecDeque::from([String::new()]);
    let mut left = LOOK;
    // Üstteki klasörler önce: aranan çoğunlukla oradadır.
    while let Some(folder) = folders.pop_front() {
        let full = parts(&folder)
            .iter()
            .fold(root.to_owned(), |at, part| at.join(part));
        for entry in fs::read_dir(full).into_iter().flatten().flatten() {
            left = left.saturating_sub(1);
            if left == 0 || files.len() == FOUND {
                return Ok(Reply::Files {
                    folder: String::new(),
                    files,
                    more: true,
                });
            }
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let here = join(&folder, &name);
            if hidden(&parts(&here)) {
                continue;
            }
            // `file_type` bağı klasör saymaz; içine girilmez.
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                folders.push_back(here);
            }
            if plain(&name).contains(&wanted) {
                files.extend(item(root, &folder, &entry, open));
            }
        }
    }
    Ok(Reply::Files {
        folder: String::new(),
        files,
        more: false,
    })
}

/// Bağı izlemeden açar.
fn open_file(path: &Path) -> Result<File> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // Boru gibi özel dosyada açarken takılıp kalmasın.
        options.custom_flags(NOFOLLOW | NONBLOCK);
    }
    let file = options.open(path);
    let file = file.map_err(|e| format!("Dosya açılamadı: {e}"))?;
    if !file.metadata().is_ok_and(|data| data.is_file()) {
        return Err("Bu bir dosya değil.".into());
    }
    Ok(file)
}
#[cfg(any(target_os = "linux", target_os = "android"))]
const NONBLOCK: i32 = 0o4000;
#[cfg(all(target_os = "linux", any(target_arch = "aarch64", target_arch = "arm")))]
const NOFOLLOW: i32 = 0o100000;
#[cfg(all(
    target_os = "linux",
    not(any(target_arch = "aarch64", target_arch = "arm"))
))]
const NOFOLLOW: i32 = 0o400000;
#[cfg(all(unix, not(target_os = "linux")))]
const NONBLOCK: i32 = 0x4;
#[cfg(all(unix, not(target_os = "linux")))]
const NOFOLLOW: i32 = 0x100;

fn read(path: &Path) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let file = open_file(path)?;
    file.take(MAX_TEXT + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Dosya okunamadı: {e}"))?;
    if bytes.len() as u64 > MAX_TEXT {
        return Err("Bu dosya 1 MB'tan büyük, burada açılmaz. Klasöründe gösterip başka programla açabilirsiniz.".into());
    }
    Ok(bytes)
}

fn stamp(bytes: &[u8]) -> String {
    files::hex(&Sha256::digest(bytes))
}

fn read_text(root: &Path, path: &str, open: bool) -> Result<Reply> {
    let bytes = read(&find(root, path)?)?;
    let name = path.rsplit('/').next().unwrap_or(path);
    Ok(Reply::File {
        text: filetext::show(name, &bytes)?,
        stamp: stamp(&bytes),
        locked: locked(root, &parts(path), open).map(str::to_owned),
        path: path.to_owned(),
    })
}

/// İzinleri korur; başkasının okuyamadığı dosya kaydedince açılmasın, betik çalışır kalsın.
fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    let rights = fs::metadata(path).ok().map(|data| data.permissions());
    files::write_atomic(path, bytes)?;
    if let Some(rights) = rights {
        let _ = fs::set_permissions(path, rights);
    }
    Ok(())
}

fn save(root: &Path, path: &str, text: &str, known: Option<&str>, open: bool) -> Result<Reply> {
    refuse(locked(root, &parts(path), open))?;
    if text.len() as u64 > MAX_TEXT {
        return Err("Metin 1 MB'ı aşıyor, buradan kaydedilemez.".into());
    }
    let name = path.rsplit('/').next().unwrap_or(path);
    let bytes = match known {
        None => {
            let full = free(root, path)?;
            let bytes = filetext::store(name, text, None)?;
            write(&full, &bytes)?;
            bytes
        }
        Some(known) => {
            let full = find(root, path)?;
            let disk = read(&full)?;
            if stamp(&disk) != known {
                return Err("Dosya siz bakarken değişti, üstüne yazılmadı. Yazdıklarınızı kopyalayıp dosyayı yeniden açın.".into());
            }
            let bytes = filetext::store(name, text, Some(&disk))?;
            if bytes != disk {
                filetrash::put(root, &full, path, true)?;
                write(&full, &bytes)?;
            }
            bytes
        }
    };
    Ok(Reply::FileSaved {
        path: path.to_owned(),
        stamp: stamp(&bytes),
        warning: filetext::warning(name, text),
    })
}

fn rename(root: &Path, path: &str, name: &str, open: bool) -> Result<String> {
    let full = find(root, path)?;
    let (above, old) = path.rsplit_once('/').unwrap_or(("", path));
    if old.is_empty() {
        return Err("Sunucunun klasörünün adı buradan değişmez.".into());
    }
    let new = join(above, name);
    good_name(name)?;
    filepath::split(&new)?;
    refuse(locked_inside(root, &parts(path), open))?;
    refuse(locked(root, &parts(&new), open))?;
    let to = full.with_file_name(name);
    // Yalnız harf büyüklüğü değişiyorsa "zaten var" denmez.
    if old.to_lowercase() != name.to_lowercase() {
        free(root, &new)?;
    }
    fs::rename(&full, &to).map_err(|e| filetrash::moved(&e))?;
    Ok(new)
}

fn delete(root: &Path, path: &str, open: bool) -> Result<()> {
    let full = find(root, path)?;
    if path.is_empty() {
        return Err("Sunucuyu silmek için Ayarlar'daki düğmeyi kullanın.".into());
    }
    refuse(locked_inside(root, &parts(path), open))?;
    filetrash::put(root, &full, path, false)
}

/// Yarım işler görünmesin diye önce gizli adla yazılır.
fn staging(root: &Path) -> Result<files::Temporary> {
    // Önceki çökmeden kalanlar. Aynı anda tek iş olduğu için süren bir iş değildir.
    for entry in fs::read_dir(root).into_iter().flatten().flatten() {
        if entry.file_name().to_string_lossy().starts_with(STAGED) {
            drop(files::Temporary(entry.path()));
        }
    }
    let name = format!("{STAGED}{}", files::random_hex(4)?);
    Ok(files::Temporary(root.join(name)))
}

fn bring(
    root: &Path,
    folder: &str,
    from: &Path,
    replace: bool,
    open: bool,
    space: Option<u64>,
) -> Result<String> {
    let name = from.file_name().and_then(|name| name.to_str());
    let name = name.ok_or("Dosyanın adı okunamadı.")?;
    good_name(name)?;
    let path = join(folder, name);
    filepath::split(&path)?;
    let above = find(root, folder)?;
    refuse(locked(root, &parts(&path), open))?;
    let there = filepath::taken(&above, name);
    if there && !replace {
        return Err(format!("\"{name}\" adında bir şey zaten var."));
    }
    let data = fs::metadata(from).map_err(|e| format!("Dosya okunamadı: {e}"))?;
    if !data.is_file() {
        return Err("Yalnız dosya getirilebilir. Klasörü zip yapıp getirin, burada açın.".into());
    }
    backup::check_space(space, data.len())?;
    let staged = staging(root)?;
    let copy = || {
        let mut to = File::create_new(&staged.0)?;
        io::copy(&mut File::open(from)?, &mut to)?;
        to.sync_all()
    };
    copy().map_err(|e| format!("Dosya kopyalanamadı: {e}"))?;
    if there {
        // Eskisi başka harf büyüklüğüyle duruyor olabilir.
        let old = fs::read_dir(&above).into_iter().flatten().flatten();
        let mut old = old.filter_map(|entry| entry.file_name().into_string().ok());
        let old = old.find(|old| old.to_lowercase() == name.to_lowercase());
        let old = join(folder, &old.unwrap_or_else(|| name.to_owned()));
        if find(root, &old)?.is_dir() {
            return Err(format!(
                "\"{name}\" adında bir klasör var, üstüne yazılmaz."
            ));
        }
        delete(root, &old, open)?;
    }
    fs::rename(&staged.0, above.join(name)).map_err(|e| filetrash::moved(&e))?;
    Ok(path)
}

fn zip_name(raw: &str) -> Result<Vec<String>> {
    // Bazı Windows programları yolu ters bölüyle yazar.
    let raw = raw.replace('\\', "/");
    let bad = || format!("Zip'te açılamayan bir yol var: {raw}. Hiçbir şey açılmadı.");
    let trimmed = raw.strip_suffix('/').unwrap_or(&raw);
    let parts: Vec<_> = trimmed.split('/').collect();
    if parts.iter().any(|part| good_name(part).is_err()) || hidden(&parts) {
        return Err(bad());
    }
    Ok(parts.into_iter().map(str::to_owned).collect())
}

fn unzip(root: &Path, path: &str, open: bool, space: Option<u64>) -> Result<String> {
    let broken = |e: zip::result::ZipError| format!("Zip açılamadı: {e}");
    let full = find(root, path)?;
    let (above, name) = path.rsplit_once('/').unwrap_or(("", path));
    let stem = match name.rsplit_once('.') {
        Some((stem, end)) if end.eq_ignore_ascii_case("zip") => stem.trim_end_matches(['.', ' ']),
        _ => return Err("Yalnız .zip dosyaları açılabilir.".into()),
    };
    let folder = find(root, above)?;
    let names = (1..100).map(|n| match n {
        1 => stem.to_owned(),
        n => format!("{stem} ({n})"),
    });
    let mut names = names.filter(|name| !filepath::taken(&folder, name));
    let target = names.next().ok_or("Aynı adda çok klasör var.")?;
    let new = join(above, &target);
    filepath::split(&new)?;
    refuse(locked(root, &parts(&new), open))?;

    let mut zip = zip::ZipArchive::new(io::BufReader::new(open_file(&full)?)).map_err(broken)?;
    if zip.len() > ENTRIES {
        return Err("Zip'te çok fazla dosya var.".into());
    }
    let mut total = 0u64;
    for i in 0..zip.len() {
        let entry = zip.by_index_raw(i).map_err(broken)?;
        total = total.saturating_add(entry.size());
        zip_name(entry.name())?;
        if entry.is_symlink() {
            return Err("Zip'te bağ (kısayol) var, güvenlik için açılmadı.".into());
        }
        if entry.encrypted() {
            return Err("Bu zip şifreli, burada açılamaz.".into());
        }
    }
    backup::check_space(space, total)?;
    let staged = staging(root)?;
    let failed = |e: io::Error| format!("Zip açılamadı: {e}");
    fs::create_dir(&staged.0).map_err(failed)?;
    let mut buffer = vec![0; 1 << 18];
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(broken)?;
        let parts = zip_name(entry.name())?;
        let place = parts
            .iter()
            .fold(staged.0.clone(), |at, part| at.join(part));
        if entry.is_dir() {
            fs::create_dir_all(&place).map_err(failed)?;
            continue;
        }
        if let Some(above) = place.parent() {
            fs::create_dir_all(above).map_err(failed)?;
        }
        // Aynı ad iki kez gelirse hata verir.
        let mut to = File::create_new(&place).map_err(failed)?;
        let mut left = entry.size();
        loop {
            let read = entry.read(&mut buffer).map_err(failed)?;
            if read == 0 {
                break;
            }
            // Söylediğinden büyük çıkan zip diski doldurmasın.
            left = left
                .checked_sub(read as u64)
                .ok_or("Zip bozuk: içindeki dosya söylediğinden büyük.")?;
            to.write_all(&buffer[..read]).map_err(failed)?;
        }
    }
    // İçinde tek klasör varsa iç içe iki klasör olmasın.
    let mut inside = fs::read_dir(&staged.0).map_err(failed)?.flatten();
    let first = inside.next();
    let alone = first.filter(|entry| inside.next().is_none() && entry.path().is_dir());
    let from = alone.map_or_else(|| staged.0.clone(), |entry| entry.path());
    fs::rename(&from, folder.join(&target)).map_err(|e| filetrash::moved(&e))?;
    Ok(new)
}

fn untrash(root: &Path, id: &str, open: bool) -> Result<String> {
    let (path, old, thing) = filetrash::find(root, id)?;
    let list = filepath::split(&path)?;
    let (above, name) = path.rsplit_once('/').unwrap_or(("", &path));
    refuse(locked(root, &list, open))?;
    // Klasörü de silinmişse yeniden açılır.
    let mut here = String::new();
    for part in parts(above) {
        let next = join(&here, part);
        if find(root, &next).is_err() {
            let place = free(root, &next)?;
            fs::create_dir(place).map_err(|e| format!("Klasör açılamadı: {e}"))?;
        }
        here = next;
    }
    let folder = find(root, above)?;
    if filepath::taken(&folder, name) {
        if !old {
            return Err(format!(
                "Eski yerinde başka bir \"{name}\" var. Önce onun adını değiştirin."
            ));
        }
        let now = find(root, &path)?;
        if !now.is_file() {
            return Err("Eski yerinde şimdi bir klasör var.".into());
        }
        // Eski hâle dönerken şimdiki de kaybolmaz.
        filetrash::put(root, &now, &path, true)?;
    }
    fs::rename(&thing, folder.join(name)).map_err(|e| filetrash::moved(&e))?;
    filetrash::forget(root, id);
    Ok(path)
}

impl Service {
    /// Bakmak ve değiştirmek; hepsi disk işidir, ayrı iş parçacığında yürür.
    pub(crate) async fn file_answer(&self, ask: Ask) -> Result<Reply> {
        let server = match &ask {
            Ask::Files { server, .. }
            | Ask::FindFiles { server, .. }
            | Ask::ReadFile { server, .. }
            | Ask::SaveFile { server, .. }
            | Ask::MakeFolder { server, .. }
            | Ask::RenameFile { server, .. }
            | Ask::DeleteFile { server, .. }
            | Ask::BringFile { server, .. }
            | Ask::Unzip { server, .. }
            | Ask::Trash { server }
            | Ask::Untrash { server, .. }
            | Ask::EmptyTrash { server, .. } => server,
            _ => return Err("Bu istek karşılanamadı.".into()),
        };
        let instance = self.instance(server)?;
        let root = instance.folder().to_owned();
        refuse_link(&root)?;
        let looks = matches!(
            ask,
            Ask::Files { .. } | Ask::FindFiles { .. } | Ask::ReadFile { .. } | Ask::Trash { .. }
        );
        if looks {
            let open = is_open(&instance.lock());
            let rust = instance.game == Game::Rust;
            let look = move || match ask {
                Ask::Files { folder, .. } => list(&root, &folder, open, rust),
                Ask::FindFiles { text, .. } => search(&root, &text, open),
                Ask::ReadFile { path, .. } => read_text(&root, &path, open),
                _ => Ok(Reply::Trash {
                    items: filetrash::list(&root),
                }),
            };
            return tokio::task::spawn_blocking(look)
                .await
                .map_err(|_| "Dosyalar okunamadı.")?;
        }
        self.change_files(instance, root, ask).await
    }

    async fn change_files(
        &self,
        instance: Arc<Instance>,
        root: PathBuf,
        ask: Ask,
    ) -> Result<Reply> {
        // Aynı klasörde iki değişiklik birbirine karışmasın.
        let _one = instance.filing.lock().await;
        self.not_closing()?;
        let open = may_write(&instance)?;
        let world = match &ask {
            Ask::RenameFile { path, .. } | Ask::DeleteFile { path, .. } => {
                !open && filepath::holds_world(&find(&root, path)?)
            }
            Ask::Untrash { .. } => !open,
            _ => false,
        };
        if world {
            // Windows açık dosyayı taşıtmaz; harita da silinen dünyayı göstermesin.
            self.maps().close(&instance.id).await?;
        }
        let space = (self.config().free_space)(&root);
        let own = instance.clone();
        let done = tokio::task::spawn_blocking(move || {
            // Beklerken sunucu açılmış olabilir; kısa işler kilit altında yapılır.
            let quick = !matches!(
                ask,
                Ask::BringFile { .. } | Ask::Unzip { .. } | Ask::EmptyTrash { .. }
            );
            let data = own.lock();
            not_busy(&data)?;
            if is_open(&data) != open {
                return Err("Sunucu bu sırada açıldı ya da kapandı. Yeniden deneyin.".to_owned());
            }
            let _still = quick.then_some(data);
            change(&root, ask, open, space)
        });
        let done = done.await.map_err(|_| "İş beklenmedik şekilde durdu.");
        if world {
            self.maps().reopen(&instance.id);
        }
        let done = done??;
        {
            let mut data = instance.lock();
            if !open {
                instance.read_invite_only(&mut data);
            }
        }
        self.publish_plugins(&instance).await;
        Ok(done)
    }
}

fn change(root: &Path, ask: Ask, open: bool, space: Option<u64>) -> Result<Reply> {
    let place = |path| Ok(Reply::FilePlace { path });
    match ask {
        Ask::SaveFile {
            path, text, stamp, ..
        } => save(root, &path, &text, stamp.as_deref(), open),
        Ask::MakeFolder { path, .. } => {
            let full = free(root, &path)?;
            refuse(locked(root, &parts(&path), open))?;
            fs::create_dir(full).map_err(|e| format!("Klasör açılamadı: {e}"))?;
            place(path)
        }
        Ask::RenameFile { path, name, .. } => place(rename(root, &path, &name, open)?),
        Ask::DeleteFile { path, .. } => delete(root, &path, open).map(|()| Reply::Done),
        Ask::BringFile {
            folder,
            from,
            replace,
            ..
        } => place(bring(root, &folder, &from, replace, open, space)?),
        Ask::Unzip { path, .. } => place(unzip(root, &path, open, space)?),
        Ask::Untrash { item, .. } => place(untrash(root, &item, open)?),
        Ask::EmptyTrash { item, .. } => {
            filetrash::empty(root, item.as_deref()).map(|()| Reply::Done)
        }
        _ => Err("Bu istek karşılanamadı.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::{Temporary, random_hex};

    fn place() -> Temporary {
        let dir = std::env::temp_dir().join(format!("slice-dosya-{}", random_hex(8).unwrap()));
        fs::create_dir(&dir).unwrap();
        Temporary(dir)
    }

    fn saved(reply: Result<Reply>) -> (String, Option<String>) {
        match reply.unwrap() {
            Reply::FileSaved { stamp, warning, .. } => (stamp, warning),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn saving_needs_the_last_seen_text() {
        let home = place();
        let root = &home.0;
        let (first, _) = saved(save(root, "a.json", "{}", None, false));
        assert!(
            save(root, "a.json", "{}", None, false).is_err(),
            "var olanın üstüne"
        );
        let (second, warning) = saved(save(root, "a.json", "{", Some(&first), true));
        assert!(warning.is_some(), "bozuk ama yazıldı");
        assert!(
            save(root, "a.json", "[]", Some(&first), false).is_err(),
            "eski damga"
        );
        assert_eq!(fs::read_to_string(root.join("a.json")).unwrap(), "{");
        // Eski hâl geri gelir, şimdiki de çöpte kalır.
        let items = filetrash::list(root);
        assert_eq!((items.len(), items[0].old), (1, true));
        untrash(root, &items[0].id, false).unwrap();
        assert_eq!(fs::read_to_string(root.join("a.json")).unwrap(), "{}");
        assert_eq!(filetrash::list(root).len(), 1);
        assert!(save(root, "a.json", "x", Some(&second), false).is_err());
        assert!(save(root, "eula.txt", "eula=true", None, false).is_err());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let script = root.join("a.sh");
            fs::write(&script, "x").unwrap();
            fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
            saved(save(root, "a.sh", "y", Some(&stamp(b"x")), false));
            let mode = fs::metadata(&script).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o755);
        }
    }

    #[test]
    fn deleted_things_come_back() {
        let home = place();
        let root = &home.0;
        fs::create_dir_all(root.join("plugins/X")).unwrap();
        fs::write(root.join("plugins/X/config.yml"), "a: 1").unwrap();
        delete(root, "plugins/X/config.yml", true).unwrap();
        delete(root, "plugins", false).unwrap();
        assert!(!root.join("plugins").exists());
        let items = filetrash::list(root);
        // Klasörü çöpte olan dosya da eski yerine döner.
        untrash(root, &items[1].id, false).unwrap();
        assert!(root.join("plugins/X/config.yml").is_file());
        let taken = untrash(root, &items[0].id, false).unwrap_err();
        assert!(taken.contains("Eski yerinde"), "{taken}");
        assert!(delete(root, "", false).is_err());
        assert_eq!(rename(root, "plugins/X", "x", false).unwrap(), "plugins/x");
        assert!(rename(root, "plugins/x", "../y", false).is_err());
        assert!(rename(root, "plugins", "slice-y", false).is_err());
        assert!(rename(root, "plugins/x/config.yml", "slice.json", false).is_err());
    }

    fn zipped(path: &Path, files: &[(&str, &str)]) {
        let mut zip = zip::ZipWriter::new(File::create(path).unwrap());
        for (name, text) in files {
            let options = zip::write::SimpleFileOptions::default();
            zip.start_file(*name, options).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
    }

    #[test]
    fn a_zip_cannot_escape_its_folder() {
        let home = place();
        let root = &home.0.join("sunucu");
        fs::create_dir(root).unwrap();
        zipped(
            &root.join("dunya.zip"),
            &[("ada/level.dat", "x"), ("ada/a\\b.txt", "y")],
        );
        assert_eq!(unzip(root, "dunya.zip", false, None).unwrap(), "dunya");
        assert_eq!(fs::read_to_string(root.join("dunya/a/b.txt")).unwrap(), "y");
        assert_eq!(unzip(root, "dunya.zip", false, None).unwrap(), "dunya (2)");
        for name in [
            "../kac.txt",
            "/tmp/kac.txt",
            "a/../../kac.txt",
            "..\\kac.txt",
            "C:\\kac.txt",
            "a:akis",
            "nul",
            "slice-rcon.json",
            "a/slice.json",
            "a//b",
            "a./b",
        ] {
            zipped(&root.join("kotu.zip"), &[("iyi.txt", "x"), (name, "x")]);
            assert!(unzip(root, "kotu.zip", false, None).is_err(), "{name}");
            assert!(!root.join("kotu").exists(), "{name}");
        }
        assert!(!home.0.join("kac.txt").exists());
        assert!(unzip(root, "dunya", false, None).is_err());
        let full = unzip(root, "dunya.zip", false, Some(0)).unwrap_err();
        assert!(full.contains("yer yok"), "{full}");
        let names = fs::read_dir(root).unwrap().flatten();
        assert!(
            names
                .map(|e| e.file_name())
                .all(|n| !n.to_string_lossy().starts_with(STAGED))
        );
    }

    #[test]
    fn files_are_brought_and_found() {
        let home = place();
        let root = &home.0.join("sunucu");
        fs::create_dir_all(root.join("plugins")).unwrap();
        let from = home.0.join("Işık.yml");
        fs::write(&from, "1").unwrap();
        assert_eq!(
            bring(root, "plugins", &from, false, true, None).unwrap(),
            "plugins/Işık.yml"
        );
        assert!(bring(root, "plugins", &from, false, true, None).is_err());
        fs::write(&from, "2").unwrap();
        bring(root, "plugins", &from, true, true, None).unwrap();
        assert_eq!(
            fs::read_to_string(root.join("plugins/Işık.yml")).unwrap(),
            "2"
        );
        assert_eq!(filetrash::list(root).len(), 1);
        fs::write(root.join("slice-rcon.json"), "gizli").unwrap();
        for text in ["ISIK", "ışık", "isik", "IŞIK", ".yml"] {
            let Ok(Reply::Files { files, .. }) = search(root, text, false) else {
                panic!()
            };
            // Türkçe olmayan `s`, `ş` yerine geçmez.
            let wanted = usize::from(!matches!(text, "ISIK" | "isik"));
            assert_eq!(files.len(), wanted, "{text}");
        }
        let Ok(Reply::Files { files, .. }) = search(root, "slice", false) else {
            panic!()
        };
        assert!(files.is_empty());
        let Ok(Reply::Files { files, .. }) = list(root, "", false, false) else {
            panic!()
        };
        assert_eq!((files.len(), files[0].path.as_str()), (1, "plugins"));
        fs::write(root.join("eula.txt"), "").unwrap();
        let eula = home.0.join("eula.txt");
        fs::write(&eula, "eula=true").unwrap();
        assert!(bring(root, "", &eula, true, false, None).is_err());
    }

    #[test]
    fn big_and_binary_files_are_not_opened() {
        let home = place();
        let root = &home.0;
        fs::write(root.join("a.log"), vec![b'x'; MAX_TEXT as usize + 1]).unwrap();
        fs::write(root.join("b.txt"), b"a\0b").unwrap();
        for path in ["a.log", "b.txt", "yok.txt", ""] {
            assert!(read_text(root, path, false).is_err(), "{path}");
        }
    }
}
