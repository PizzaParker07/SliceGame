# SliceGame

Birden fazla oyunu destekleyecek, açık kaynak oyun sunucusu yöneticisi. İlk hedef Rust, sonra Minecraft. Arayüz native Rust ile, [GPUI](https://gpui.rs) üzerinde.

> **Durum:** Bu, sahte verilerle çalışan bir arayüz örneği. Henüz gerçek bir sunucu kurmaz veya yönetmez.

![Harita](docs/gorseller/harita.png)

## Çalıştırma

```bash
cargo run --release
```

Gerekenler:

- **Windows:** Visual Studio Build Tools (C++) ve Windows SDK
- **Linux:** `clang`, `libxkbcommon-x11-dev`, `libwayland-dev`, `libx11-xcb-dev`, `libfontconfig-dev` ve Vulkan sürücüsü

## Harita

| Hareket | İşlev |
|---|---|
| Sürükle | Kaydır |
| Tekerlek | Yakınlaş, uzaklaş |
| Avatara tıkla | Takibe al |
| Avatara sağ tıkla | Envanter, sustur, at, yasakla |
| Boş yere sağ tıkla | Işınlan, airdrop, ayı yerleştir |
| Ctrl+F | Menüde ara |

## Yapı

- `crates/slice-app`: Uygulama. Sahte veriler `data.rs` ve `map.rs` içinde.
- `tools/harita`: Örnek harita görüntüsünü üretir.
- `crates/slice-map`: Ertelenen 3D harita denemesi. Uygulama kullanmaz.
- `docs`: Görsel dil ve mimari kararlar.

## Üçüncü taraf

Inter ve Geist Mono (OFL), Phosphor simgeleri (MIT), DiceBear avatarları (`assets/avatars/KAYNAK.md`).
