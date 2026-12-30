# SliceGame

Oyun sunucusu yöneticisi. Kod herkese açık görülür ama tüm hakları saklıdır (bkz. `LICENSE`). Önce Minecraft, sonra Rust. Tamamı Rust dili, arayüz GPUI.

- Önce `docs/mimari.md` dosyasını oku. Crate sınırlarına uy.
- Kod adları İngilizce; yorumlar, belgeler ve kullanıcıya görünen yazılar Türkçe.
- Her değişiklikte: `cargo fmt --all`, `cargo clippy -p <crate> --all-targets` (uyarısız), `cargo test -p <crate>`.
- Yeni bağımlılık eklemeden önce gerçekten gerekli mi bak. GPL/AGPL bağımlılık ekleme.
- Oyunların dosyalarını (doku, model, ses) repoya ya da pakete koyma. Kullanıcı isterse uygulama onları çalışırken oyunun kendi adresinden indirir (bkz. `docs/kesif.md`).
- Tasarım: `docs/taslaklar/A-minecraft` (ana hedef) ve `docs/taslaklar/A`.
