# SliceGame

Birden fazla oyunu destekleyecek, açık kaynak oyun sunucusu yöneticisi. Önce Minecraft, sonra Rust. Arayüz native Rust ile, [GPUI](https://gpui.rs) üzerinde.

> **Durum:** Bu, sahte verilerle çalışan bir arayüz örneği. Henüz gerçek bir sunucu kurmaz veya yönetmez.

![Harita](docs/gorseller/harita.png)

## Çalıştırma

```bash
cargo run --release
```

Gerekenler:

- **Windows:** Visual Studio Build Tools (C++) ve Windows SDK
- **Linux:** `clang`, `libxkbcommon-x11-dev`, `libwayland-dev`, `libx11-xcb-dev`, `libfontconfig-dev` ve Vulkan sürücüsü

## Kullanım

Alttaki dock ile gezilir. Haritada sürükle ve tekerlekle yakınlaş; yüze tıklayınca oyuncunun kartı açılır, soldan Nether ve End seçilir.

## Yapı

- `crates/slice-app`: Arayüz. Şimdilik `data.rs` içindeki örnek verilerle çalışır.
- `crates/slice-proto`: Arayüz ile servisin ortak dili.
- `crates/slice-map`, `tools/harita`: Rust oyunu için ilk denemeler. Uygulama kullanmaz.
- `docs`: Mimari, görsel dil, tasarım taslakları ve kararlar.

## Üçüncü taraf

Geist ve Geist Mono (OFL), Phosphor simgeleri (MIT). Yüzler, eşyalar ve haritalar kodla çizilir.
