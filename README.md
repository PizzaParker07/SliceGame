# SliceGame

Birden fazla oyunu destekleyen oyun sunucusu yöneticisi. Minecraft ve Rust. Arayüz native Rust ile, [GPUI](https://gpui.rs) üzerinde.

> **Durum:** Geliştiriliyor. Minecraft sunucusu kurar, yönetir ve haritasını gösterir. Rust sunucusu kurar, açar, haritasını 2B ve 3B gösterir; yedek ve güncelleme henüz yok.

![Harita](docs/gorseller/harita.png)

## Çalıştırma

```bash
cargo build --release
```

```bash
cargo run --release --bin slicegame
```

Gerekenler:

- **macOS:** Xcode
- **Windows:** Visual Studio Build Tools (C++) ve Windows SDK
- **Linux:** `clang`, `libxkbcommon-x11-dev`, `libwayland-dev`, `libx11-xcb-dev`, `libfontconfig-dev` ve Vulkan sürücüsü

## Kullanım

Alttaki dock ile gezilir. Haritada sürükle ve tekerlekle yakınlaş; yüze tıklayınca oyuncunun kartı açılır, soldan Nether ve End seçilir.

## Yapı

- `crates/slice-app`: Arayüz. Servise bağlanır; `--ornek` ile sunucusuz gezilir.
- `crates/slice-service`: Paper kurar, çalıştırır ve izler.
- `crates/slice-mcmap`: Dünya dosyasından harita çizer.
- `crates/slice-rustmap`: Rust oyununun haritasını çizer.
- `crates/slice-seed`: Minecraft dünyasını tohumdan hesaplar.
- `crates/slice-proto`: Arayüz ile servisin ortak dili.
- `crates/slice-map`, `tools/harita`: Rust oyunu için ilk denemeler. Uygulama kullanmaz.
- `docs`: Mimari, görsel dil, tasarım taslakları ve kararlar.

## Lisans

Tüm hakları saklıdır; bkz. [LICENSE](LICENSE). Kod görülebilir ama izinsiz kullanılamaz, kopyalanamaz ve dağıtılamaz.

## Üçüncü taraf

Geist ve Geist Mono (OFL), Phosphor simgeleri (MIT). Yüzler, eşyalar ve haritalar kodla çizilir.

## Hangi adreslere bağlanır?

- Sunucu, Java ve eklenti dosyaları: PaperMC, Mojang, Fabric, Forge, NeoForge, Adoptium, Modrinth.
- Rust sunucusu: Valve'ın SteamCMD'si ve Steam.
- Oyuncu yüzleri: oyuncunun adı ya da kimliği Mojang'a sorulur.
- Özgün dokular: yalnızca sen "İndir" deyince, Mojang'dan.
- Eşya simgeleri: mcitemgallery.com.

SliceGame'in Mojang, Microsoft, Facepunch ya da Valve ile bağlantısı yoktur. Sunucu verilerin hiçbir yere yüklenmez.
