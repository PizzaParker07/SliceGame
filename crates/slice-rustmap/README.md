# slice-rustmap

Rust oyununun `.map` dosyasını okur. Yalnızca dosya okur: ağ, süreç ve oyunun kendisi gerekmez.

## Okuyucu

```rust
let map = MapFile::open("server/koy/proceduralmap.3000.777.291.map")?;
let y = map.height(-113.5, -49.7);        // metre; x doğu, z kuzey, orta (0, 0)
let bits = map.topology_at(0.0, 0.0);     // topology::ROAD | ...
for prefab in &map.prefabs { /* yer, dönüş, ölçek, kimlik */ }
for line in &map.lines { /* yol, nehir, ray, elektrik hattı */ }
```

- Yalnızca 10. sürüm okunur (2026 sonundaki sunucunun yazdığı). Başkası `Error::Version` verir.
- Bozuk ya da yarım dosya hatadır. Açılmışı 512 MB'ı aşan dosya okunmaz.
- Prefab'ın adı dosyada yoktur, kimliği vardır: `prefab_id(yol)`.

## Gerçek sunucuyla doğrulananlar

Sürüm 2638, 30 Aralık 2026. Yanıtlar `entity.find_entity` ve `world.monuments`'tan.

- Eksenler: satır kuzeye, sütun doğuya artar. Diğer üç olasılıkta fark 14 – 17 metredir.
- Yükseklik `adım / 32766 × 1000 − 500` metre. 1500 metrelik haritada 1059 cevher ve ağacın yüksekliği
  ile fark: medyan 3 mm, %90'ında 4 cm'den az.
- Dosyada iki yükseklik katmanı vardır; varlıkların durduğu `height` okunur. `terrain` bazı yerlerde
  ondan ayrılır (1500 metrede hücrelerin %3'ü), kullanılmaz.
- Su katmanı yalnızca nehir ve gölleri taşır, denizde boştur. Deniz 0 metredir.
- Prefab kimliği, yolun MD5'inin ilk dört baytıdır: `world.monuments`'taki 18 yolun 18'i tuttu.
- **Ağaçlar ve cevherler dosyada yoktur**: sunucu onları açılınca diker. "Decor" prefab'ları kaya ve
  benzeridir.
