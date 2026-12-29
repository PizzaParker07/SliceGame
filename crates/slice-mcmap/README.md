# slice-mcmap

Minecraft Java dünya klasöründen kuşbakışı harita karosu üretir. Dünya klasörüne hiçbir şey yazmaz.

![Sentetik dünyadan örnek](../../docs/gorseller/mcmap-ornek.png)

## Kullanım

```rust
let map = Map::open("servers/koy-smp/world", "cache/koy-smp")?;
let png = map.tile(World::Overworld, 0, -1, 0); // Option<Vec<u8>>, orada chunk yoksa None
let degisen = map.refresh();                    // Vec<Tile>, bütün zoom'larıyla
let dolu = map.tiles(World::Overworld, 0);      // haritanın sınırlarını bulmak için
```

- `Map` birden çok iş parçacığından aynı anda çağrılabilir. Çağrılar beklemelidir; servis onları
  `spawn_blocking` benzeri bir yerde çalıştırmalı.
- `refresh()` ucuzdur, karo çizmez. Sunucu dünyayı diske yazdıkça (`save-all` ya da otomatik
  kayıt) değişiklik görünür. Yeniden kaydedilmiş ama görünüşü değişmemiş chunk, yüzeyi hâlâ
  bellekteyse karoyu değişmiş saydırmaz.
- Silinen karo da `refresh()` listesinde gelir; `tile()` artık `None` döndürür.
- Zoom 0..=8. Zoom 0'da 128×128 blok = 512×512 PNG.
- Önbellek silinebilir. Servis kapalıyken değişen dünya kendiliğinden anlaşılır.

## Sahne: değişiklik uygulanmış parça

"Zararlar" ekranı için: dünyanın bir parçasını, bazı blokları değiştirilmiş gibi çizer.

```rust
let alan = [-58, -42, 38, 22]; // blok, [x0, z0, x1, z1)
let sonra = map.scene(World::Overworld, alan, 16, &[]);
let once = map.scene(World::Overworld, alan, 16, &[BlockChange {
    x: 4, y: 71, z: -9,
    block: Some("minecraft:oak_stairs[facing=east]".into()), // None: hava
}]);
let kareler = map.scenes(World::Overworld, alan, 16, &degisiklik_listeleri); // chunk'lar bir kez okunur
```

- Değişiklikler diskteki dünyanın üstüne konur. Kareler birbirinden bağımsızdır: her liste, o karede
  diskten farklı olan bütün blokları içermelidir. Aynı bloğa son yazılan geçerlidir.
- Disk her çağrıda yeniden okunur; karo önbelleği kullanılmaz ve değişmez.
- `scale` 4 ve katları, en çok 32. Ayrıntı blok başına 4 pikseldir, üstü keskin büyütmedir.
- Sınırlar `MAX_AREA`, `MAX_PIXELS`, `MAX_FRAMES`, `MAX_CHANGES`. Aşılırsa ya da alanda hiç chunk
  yoksa `None`. Üretilmemiş chunk'taki değişiklik yok sayılır, orası saydam kalır.
- Su akmaz, kum düşmez; yalnızca verilen bloklar değişir.

## Komut satırı örnekleri

```sh
cargo run --release -p slice-mcmap --example sentetik -- /tmp/dunya          # deneme dünyası yazar
cargo run --release -p slice-mcmap --example harita -- /tmp/dunya cikti.png  # büyük PNG
cargo run --release -p slice-mcmap --example harita -- /tmp/dunya nether.png --dunya nether --alan -120 -75 240 150
cargo run --release -p slice-mcmap --example hiz -- /tmp/dunya               # süre ölçer
cargo run --release -p slice-mcmap --example sahne -- /tmp/kareler           # yıkılan ev, 12 kare
```

## Okunan biçimler

| Sürüm | Fark |
|---|---|
| 1.18 – 1.21 | `region`, `DIM-1`, `DIM1`; eski Paper'da `<dünya>_nether/DIM-1`, `<dünya>_the_end/DIM1` |
| 26.1 | Her boyut `dimensions/minecraft/<ad>/region` altında |
| 26.3 | Palette `Name`/`Properties` yerine `id`/`properties`, varsayılan durum düz metin |
| 26.4 | `Status` → `status`; biyomlar 4×4×4 hücre yerine blok başına |

Klasör düzeni [Paper duyurusundan](https://papermc.io/news/26-1), chunk alanları
[Minecraft Wiki](https://minecraft.wiki/w/Chunk_format)'den alındı. `fastanvil` kullanılmadı: son sürümü (0.32)
26.3 ve sonrasının palet alanlarını tanımıyor.

Zlib, gzip, sıkıştırmasız, LZ4 ve ayrı `.mcc` dosyaları okunur. Bozuk, yarım, yanlış yere yazılmış
ya da üretimi bitmemiş chunk saydam kalır.

## Renkler

Hepsi `src/blocks.rs` ve `src/biomes.rs` içinde elle seçildi; oyunun dosyalarından alınmadı.
Tabloda olmayan blok adına bakılarak tahmin edilir, o da olmazsa nötr gri çizilir.

## Bilinen eksikler

- **Gerçek dünyada denenen:** Paper 26.3, üç boyut, boyut başına 512×512 blok. Çalışan sunucuda, 26.4 dünyasında ve çok büyük dünyada denenmedi.
  26.4'ün blok başına biyomlarında sıranın bloklarla aynı (Y, Z, X) olduğu varsayıldı.
- LZ4 yalnızca elle yazılmış küçük bir örnekle denendi.
- Üst zoom'un ilk isteği altındaki bütün karoları çizer. Zoom 5 bin karo demektir; büyük dünyada
  servis bunları önceden, arka planda istemeli.
- 1.18 öncesi chunk'lar (dünya yükseltilmiş ama o bölgeye gidilmemişse) saydam kalır.
- Nether'da tavanın altındaki ilk 8 bloktan yüksek boşluğun zemini çizilir; tavanın üstündeki
  yapılar ve alt kattaki mağaralar görünmez.
- Zoom 0'da gölge en çok 8 blok uzar. Veri paketiyle eklenen boyutlar okunmaz.
- Çit, sarmaşık, ray gibi ince bloklar yöne bakmadan aynı desenle çizilir.
