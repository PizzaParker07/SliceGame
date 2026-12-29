# SliceGame

Birden fazla oyunu destekleyecek, açık kaynak oyun sunucusu yöneticisi. İlk hedef Rust, sonra Minecraft. Tamamı native Rust: arayüz [GPUI](https://gpui.rs), 3D harita [wgpu](https://wgpu.rs).

> **Durum:** Bu, sahte verilerle çalışan bir arayüz örneği. Henüz gerçek bir sunucu kurmaz veya yönetmez.

![Genel bakış](docs/gorseller/genel-bakis.png)

## Çalıştırma

```bash
cargo run --release
```

Gerekenler:

- **Windows:** Visual Studio Build Tools (C++) ve Windows SDK
- **Linux:** `clang`, `libxkbcommon-x11-dev`, `libwayland-dev`, `libx11-xcb-dev`, `libfontconfig-dev` ve Vulkan sürücüsü

Haritayı 100 bin ek yapı parçasıyla zorlamak için `SLICE_EXTRA=100000` ortam değişkenini ayarla. FPS haritanın sağ üstünde yazar.

## Harita kontrolleri

| Hareket | İşlev |
|---|---|
| Sol tuşla sürükle | Kaydır |
| Sağ tuşla sürükle | Döndür |
| Tekerlek | Yakınlaş, uzaklaş |
| Avatara tıkla | Oyuncuyu seç ve takip listesine al |
| Sağ tık | Işınlan, airdrop, ayı yerleştir |

## Yapı

- `crates/slice-map`: 3D harita motoru. Arayüzden habersizdir.
- `crates/slice-app`: GPUI arayüzü. Bütün sahte veriler `data.rs` ve `slice-map/src/world.rs` içindedir.
- `docs/tasarim.md`: Arayüzün görsel dili.
- `docs/kararlar`: Mimari kararlar ve nedenleri.
