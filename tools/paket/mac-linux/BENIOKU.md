# Mac paketini Linux'ta yapmak

GitHub'ın Mac makinesi olmadan Mac paketini üretir:

```bash
tools/paket/mac-linux/yap.sh apple-silicon
```

```bash
tools/paket/mac-linux/yap.sh intel
```

Çıktı `target/paket/SliceGame-<sürüm>-mac-<ad>.zip`. x86_64 Linux, rustup, `cc`, `curl`, `xz`, `patch` ve `python3` ister; gerisini kendisi indirir (`target/mac-linux/`). İlk çalıştırma yaklaşık 5 dakika sürer.

**Böyle yapılan paketin Mac'te açıldığı henüz görülmedi.** Actions'taki pencere denemesi (`duman.py`) burada yapılamaz.

## Nasıl çalışır

- **Araçlar sabittir:** Zig 0.13.0 ve rcodesign 0.29.0, SHA-256 özetleriyle. Bağlayıcı (`rust-lld`) ve denetim araçları `rust-toolchain.toml`daki Rust ile gelir.
- **Apple'ın SDK'sı kullanılmaz.** `cagrilar.txt`, macOS'tan çağırdığımız adları ve kütüphanelerini tutar; `cagrilar.py tanim` bağlayıcıya tanım dosyalarını bundan üretir. Liste, Mac'te derlenmiş 0.1.2 programlarımızdan çıkarıldı. `libSystem`'ın tanımı Zig'den gelir.
- **C kodu** Zig ile derlenir (`zig.sh`).
- **Ekran kartı kodları** Xcode ister. Bu yüzden `gpui_platform/runtime_shaders` açılır: kodlar metin olarak programa girer, uygulama açılırken Mac'te derlenir. `gpui_platform_apple` bu işi Linux'ta atladığı için yamalanır (`gpui_platform_apple.patch`). Yama kaynağın kopyasında uygulanır, depo değişmez.
- **İmza** `rcodesign` ile ad-hoc'tur, CI'daki `codesign -s -` ile aynı türden. `rcodesign verify` ad-hoc imzada Apple'ınkinde de hata verir, kullanılmaz.

## Denetim

Her paket sonunda zorunludur, düşerse zip çıkmaz:

- `cagrilar.py denetle`: her çağrının kütüphanesi yazılı ve listedekiyle aynı, listede olmayan çağrı ya da kütüphane yok, mimari, en eski macOS 12.0, adres tablosunun biçimi, imza, ekran kartı kodlarının metni.
- `icerik.py`: pakette oyunların dosyası yok.
- Bağımlılıklar `Cargo.lock` ile aynı.

## Yeni bir çağrı çıkarsa

Bağlayıcı `undefined symbol: _Ad`, denetim "listede olmayan çağrı" der. Yerini tahmin etme: o adı tanımlayan crate'in `#[link(name = "...")]` satırına ya da Apple'ın belgesine bak, en eski macOS sürümünün 12 olduğunu gör, sonra `cagrilar.txt`'de o kütüphanenin altına ekle. Bitmiş programda kalmayan ad `bağ` diye işaretlenir.

Mac'te derlenmiş iki paket varsa liste onlardan yenilenir:

```bash
tools/paket/mac-linux/cagrilar.py cikar <arm64 SliceGame.app> <x86_64 SliceGame.app>
```
