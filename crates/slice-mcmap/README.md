# slice-mcmap

Minecraft Java dünya klasöründen kuşbakışı harita karosu üretir. Dünya klasörüne hiçbir şey yazmaz.

![Sentetik dünyadan örnek](../../docs/gorseller/mcmap-ornek.png)

## Kullanım

```rust
let map = Map::open("servers/koy-smp/world", "cache/koy-smp")?;
let png = map.tile(World::Overworld, 0, -1, 0); // Option<Vec<u8>>, orada chunk yoksa None
let degisen = map.refresh();                    // Vec<Tile>, bütün zoom'larıyla
let dolu = map.tiles(World::Overworld, 0);      // haritanın sınırlarını bulmak için
let yapilar = map.places(World::Overworld);     // köy, tapınak... yarım chunk'lardakiler dahil
```

- `Map` birden çok iş parçacığından aynı anda çağrılabilir. Çağrılar beklemelidir; servis onları
  `spawn_blocking` benzeri bir yerde çalıştırmalı.
- `refresh()` ucuzdur, karo çizmez. Sunucu dünyayı diske yazdıkça (`save-all` ya da otomatik
  kayıt) değişiklik görünür. Yeniden kaydedilmiş ama görünüşü değişmemiş chunk, yüzeyi hâlâ
  bellekteyse karoyu değişmiş saydırmaz.
- Silinen karo da `refresh()` listesinde gelir; `tile()` artık `None` döndürür.
- Zoom 0..=8. Zoom 0'da 128×128 blok = 512×512 PNG.
- `places()` ilk çağrıda bütün chunk'ları okur, sonra yalnızca yenileri; arka planda çağrılmalı.
  Yer, yapının ilk parçasının ortasıdır. Sonuç diske saklanmaz.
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
- `scale` 4 ve katları, en çok 32. Dokular yokken ayrıntı blok başına 4 pikseldir, üstü keskin büyütmedir.
- Sınırlar `MAX_AREA`, `MAX_PIXELS`, `MAX_FRAMES`, `MAX_CHANGES`. Aşılırsa ya da alanda hiç chunk
  yoksa `None`. Üretilmemiş chunk'taki değişiklik yok sayılır, orası saydam kalır.
- Su akmaz, kum düşmez; yalnızca verilen bloklar değişir.

## 3B parça

```rust
let parca = map.solid(World::Overworld, -1, 0); // Option<Piece>, 32×32 blok; x = blok / 32
let doku = map.atlas().png();                   // parçalardaki uv bu resmin pikselleridir
```

- Biçim `slice_proto::solid` içindedir. Parça diske saklanmaz, her çağrıda dünyadan örülür.
- Dokular yokken `Atlas::plain()` kullanılır: gri desenler; asıl renk köşenin `tint` alanındadır.
- Her doku atlasta 4×4 kez yinelenir. Aynı yüzler en çok 4×4 blokluk dörtgenlerde birleşir ve
  dokusu gerilmez; çizen tarafın bir şey yapması gerekmez.
- Gökten ya da dünyanın açık kenarından 12 adımdan uzak boşluklar örülmez; görünen boşluğun ucu
  karanlık bir kapakla kapanır. Zeminin içinden gök görünmemeli: `parca ... --denetle` bunu ışınlarla arar.
- Bütünüyle ışıksız yüz yoktur (en az 1 gök ışığı): çizen taraf öylelerini uzaktan atlayabilir.
- Yapraklar bir bütün sayılır: iç yüzleri örülmez, blok başına tek ışık ve gölge tonu vardır, beş
  yanı dolu iğne delikleri kapanır. Loş mağara duvarlarında da köşe ayrıntısı yoktur.
- Alçak bloklar (kar, halı, patika, alt basamak) da birleşir, aralarındaki yanlar atılır. Üst üste aynı
  sarmaşık ve benzeri levhalar dörderli tek dörtgendir. Mangrov kökünün boşlukları yaprak gibi dolar.
- Neyin yer tuttuğunu `parca ... --dokum` yazar.
- Çapraz bitki ve duvardaki levhalar (`face` 6) tek yüzdür; çizen taraf iki yandan da göstermelidir.
- Komşu chunk yoksa kenar, kesilmiş pasta gibi yan yüzlerle kapanır. Dünyanın altı kapanmaz.
- Işık chunk'tan okunur. Gök ışığı kaydı yoksa (Nether, End) açık yer 15, içerisi uzaklığa göre
  azalır; Nether'ın karanlığını çizen taraf ayarlar.
- Nether'da tavan kaldırılır: her sütunda en az 8 blokluk ilk salonun üstü, salon yoksa y 96'dan yukarısı.
- `map.stamp(world, x, z)` parçanın kimliğidir; saklanan parça onunla geçerli sayılır. 2B karoyu
  değiştirmeyen yer altı değişikliklerini de yakalar. Son `refresh()`'teki hâli söyler.
- `spare` su yüzeyinde 1, ışık yayan yüzde 2, başka her yerde 0'dır. Işık yayan blokların kendi
  yüzlerinde blok ışığı 15'tir; fırın ve balkabağı fenerinin yalnızca ağzı 2 olur.

### Uzak parça

`map.far(world, x, z)` ufku doldurmak içindir: 128×128 blok, 4×4 blokluk hücreler, yalnızca yüzey.
`x` ve `z` zoom 0 karosununkidir; o karo `refresh()` listesinde gelince bu da eskir. `far_stamp` kimliğidir.

- Biçim ve birim yakın parçayla aynıdır (bloğun 1/16'sı). Doku yoktur, renk `tint`'tedir.
- Dörtgenler 32 blokluk kareleri aşmaz. Yakın parçası çizilen karenin kaba dörtgenleri atlanmalı;
  nasıl yapılacağı `examples/parca.rs` içindedir. Kare kenarındaki yanlar aradaki farkı kapatmak
  için aşağı uzanır.
- Su, `clear` içinde tek yüzey ve altında koyu bir tabandır; deniz dibi örülmez.

### Özgün dokular

```rust
// klasör/assets/minecraft/{blockstates,models,textures/block,textures/colormap}
map.set_atlas(Arc::new(Atlas::from_folder(klasor)));
```

- `Atlas::from_folders(&[oyun, mod1, mod2])` modların `assets/<ad alanı>` klasörlerini de okur. Önce
  gelen klasör kazanır. En çok 4000 doku; fazlası alınmaz, o bloklar düz renge düşer. Jar açmak
  servisin işidir. Kendi yükleyicisiyle (OBJ gibi) çizilen mod modelleri kaba biçimde kalır.
- Dokular Mojang'ındır: repoda, testte ya da pakette yoktur. Servis kullanıcı isteyince indirir.
- `models/block` ve `blockstates` JSON'ları olduğu gibi, dokular `.png` olarak gerekir. Modeller
  gerektikçe okunur; klasör atlas kullanıldığı sürece durmalıdır.
- Eksik ya da bozuk dosya hata değildir, o blok kendi desenimizle çizilir. Oyunun kodla çizdiği
  bloklar (sancak, kafa, eski sürümlerde yatak ve sandık) da kaba biçimdedir.
- Dokular 16×16'ya getirilir, animasyonların ilk karesi kullanılır. Rastgele dönen görünüşlerin
  ilki seçilir. Yaprakların boşlukları koyu renkle doldurulur.
- 26.3'ten beri dünya dosyası varsayılan özellikleri yazmaz; sık görülen varsayılanlar
  `assets.rs` içindeki `usual` işlevindedir.
- Eski düzenler `src/skins.rs` içindedir: 1.8 – 1.12 (`textures/blocks`, eski dosya adları), 1.6 – 1.7
  (blok modeli yok: kaba biçim + doku) ve 1.5 (`assets` yok; `textures/blocks` ve `misc/grasscolor.png`
  klasörün kökünde). 1.5 öncesi (`terrain.png`) okunmaz.
- Denenen dosyalar: 1.5.2, 1.7.10, 1.8.8, 1.12.2, 1.16.5, 1.21.1 ve 26.4.1.

Atlas özgünse 2B harita da dokuludur:

- Zoom 0 (blok başına 4 piksel) dokunun 4×4'e küçültülmüşüyle, uzak zoom'lar ondan küçültülerek çizilir.
- `map.close(world, x, z)` yakın karodur: 32×32 blok, blok başına 16 piksel, 512×512 PNG. Bir zoom 0
  karosunda 4×4 tanesi vardır. Dokular yoksa `None`. Diske saklanmaz.
- `scene`/`scenes`, `scale` 16'nın katıysa dokunun bütün ayrıntısını gösterir.
- Dikey duran bitki ve ekinlerin resmi yere yatırılır. Çiçekler zoom 0'da bizim noktalarımızla kalır.
- Önbellek hangi dokuyla çizildiğini bilir; `set_atlas` sonrası karolar kendiliğinden yenilenir ama
  `refresh` bunu bildirmez.

## Tohum karosu

```rust
impl Guess for Tohum { /* surface(x0, z0, step, n) -> Vec<GuessColumn> */ }
let png = guess_tile(&tohum, &map.atlas(), World::Overworld, 0, -1, 0); // Option<Vec<u8>>
```

Gezilmemiş yerlerin, tohumdan hesaplanan yüzeyden çizilmiş karosu. Zoom ızgarası ve boyut `tile` ile
aynıdır. Hesabı `Guess`'i uygulayan yapar; `slice-mcmap` yalnızca çizer.

- `GuessColumn`: yüzey biyomu, en üst katı bloğun yüksekliği (su altındaysa dibi; `VOID` boşluk) ve
  varsa en üst sıvı bloğu. Nether'da sıvı lav sayılır.
- `step` hep 4'ün katıdır, köşeler ona hizalıdır. Zoom 0'da kenarlıklarla 48×48, 1'de 80×80, 2'de
  140×140, 3'te 136×136, 4'te 134×134, 5–8'de 132×132 nokta istenir (zoom 2'de aralık 4 blok, 8'de 256).
- Zoom 0 ve 1 gerçek karoların çizim kodundan geçer: aynı gölge, renk, su, özgün doku. Uzak zoom'larda
  zemin örnek başına tek renktir; ağaç taçları zoom 4'e kadar tek tek, sonra ortalama ton ve benek
  olarak çizilir. Ton ve benek ayrıntılı çizime göre testle tutulur.
- Ağaç, çiçek ve otların yeri tahmin değildir; konuma bağlı dokudur. Yapılar çizilmez.
- Karo diske saklanmaz.

### Diske yazılmamış bloklar

`map.overlay(world, &[BlockChange], SystemTime::now())` oyunun belleğindeki değişikliği diskin üstüne koyar; karo, parça ve kimlikler onu görür. Değişen karolar döner.

- Blok, chunk yeniden yazılınca bırakılır: diskte aynısı görünüyorsa hemen, dosya bazı özellikleri yazmamışsa 2 sn, her durumda değişiklikten 15 sn sonraki kayıtta. Aynı saniyede yazılmış eski blok geri gelmez.
- Dünya başına 200.000 blok; taşınca en eskiler gider. `clear_overlay` hepsini bırakır.
- Açılan yere gök ve blok ışığı yayılır, konan ışık çevresini aydınlatır. Kararan yer kayda kadar eski ışığında kalır.
- Bedeli: `--example canli`. Burada 4913 blok koymak 1 ms, parçayı örmek 9 ms.

### Tahminin 3B'si

```rust
map.far_with(&tohum, World::Overworld, x, z);   // ufuk, `far` ızgarası
map.solid_with(&tohum, World::Overworld, x, z); // yakın, `solid` ızgarası
```

- Kayıtlı chunk'lar gerçek, kalanı tahmindir; ikisi tek parçada örülür, sınırda yarık kalmaz. Hepsi
  kayıtlıysa sonuç `far` ve `solid` ile aynıdır, tahmin hiç sorulmaz.
- Dünya klasörü yoksa `guess_far` ve `guess_near`. Nether ve End'de tahmin yoktur, `None` döner.
- Kimlikleri `far_stamp_with` ve `stamp_with`: boş yerde de sayı verir, çevredeki ilk chunk kaydedilince
  değişir. Tohumu ve sürümü içermez, saklayan eklemelidir.
- Ağaçlar 2B tahmin karosundakilerle aynı yerdedir. Mağara, yapı ve göl kıyısı ayrıntısı yoktur.
- `surface` aralığı hep 4'tür: ufukta 48×48, yakında 22×22 nokta.

## Komut satırı örnekleri

```sh
cargo run --release -p slice-mcmap --example sentetik -- /tmp/dunya [orman]  # deneme dünyası yazar
cargo run --release -p slice-mcmap --example harita -- /tmp/dunya cikti.png  # büyük PNG
cargo run --release -p slice-mcmap --example harita -- /tmp/dunya nether.png --dunya nether --alan -120 -75 240 150
cargo run --release -p slice-mcmap --example hiz -- /tmp/dunya               # süre ölçer
cargo run --release -p slice-mcmap --example sahne -- /tmp/kareler           # yıkılan ev, 12 kare
cargo run --release -p slice-mcmap --example parca -- /tmp/dunya 3b.png --tohum --uzak 4   # 3B, kaydedilmemiş yerler tahmin
cargo run --release -p slice-mcmap --example tohum -- tohum.png 0            # tahmin + gerçek yan yana
cargo run --release -p slice-mcmap --example parca -- /tmp/dunya parca.png [--dokular KLASÖR] [--uzak 3] [--denetle] [--dokum]  # 3B parçaların basit görüntüsü
```

## Okunan biçimler

Biçim her chunk'ın kendisinden anlaşılır; güncellenmiş dünyada eski ve yeni chunk yan yana çizilir.

| Sürüm | Fark |
|---|---|
| 1.2 – 1.12 | Palet yok: `Blocks`, `Add`, `Data` dizilerinde sayısal kimlik; biyomlar bayt |
| 1.13 – 1.15 | `Level` sarmalı, dizinleri kelimeler arasında taşan `BlockStates`, sayı biyomlar |
| 1.16 – 1.17 | `Level` sarmalı, dizinler taşmaz, sayı biyomlar |
| 1.18 – 26.2 | Kökte `sections`, biyomlar bölüm içinde palet |
| 26.3 | Palette `Name`/`Properties` yerine `id`/`properties`, varsayılan durum düz metin |
| 26.4 | `Status` → `status`; biyomlar 4×4×4 hücre yerine blok başına |

Sayısal kimlikler `src/numbers.rs` içindeki tabloyla bugünkü adlara çevrilir. Mod bloklarının numarası
dünyaya özeldir: adları `level.dat` içindeki Forge kaydından (`FML/Registries`, 1.7'de `ItemData`)
okunur, dosya değişince yenilenir. 1.6 ve öncesi yalnızca modun adını yazar.

Klasör şu sırayla seçilir:

1. `dimensions/minecraft/<ad>/region` (26.1 ve sonrası), içinde bölge dosyası varsa.
2. Paper'ın `<dünya>_nether/DIM-1/region` ve `<dünya>_the_end/DIM1/region` klasörleri ya da Vanilla,
   Fabric ve Forge'un `DIM-1/region`, `DIM1/region` klasörleri. İkisi de doluysa en son yazılan.

Ana dünyanın eski yeri `region`'dır. `mod_dimensions()` modların eklediği boyutları listeler ama
`Map` onları henüz çizmez.

Klasör düzeni [Paper duyurusundan](https://papermc.io/news/26-1), chunk alanları ve biyom numaraları
[Minecraft Wiki](https://minecraft.wiki/w/Chunk_format)'den alındı. `fastanvil` kullanılmadı: son
sürümü (0.32) 26.3 ve sonrasının palet alanlarını tanımıyor.

Zlib, gzip, sıkıştırmasız, LZ4 ve ayrı `.mcc` dosyaları okunur. Bozuk, yarım, yanlış yere yazılmış
ya da üretimi bitmemiş chunk saydam kalır.

## Renkler

Dokular yokken kullanılan renkler `src/blocks.rs` ve `src/biomes.rs` içinde elle seçildi; oyunun ya
da modların dosyalarından alınmadı. Tabloda olmayan blok adındaki kelimelerden tahmin edilir: malzeme (`copper`, `marble`,
`maple`), boya (`red_`), biçim (`_ore`, `_leaves`, `_slab`, `glass`). Hiçbiri tanınmazsa mod bloğu,
modunun ad alanından türeyen griye yakın bir tonda çizilir; aynı modun blokları birlikte durur.

## Bilinen eksikler

- **Gerçek dünyada denenen:** Paper 26.3, üç boyut, boyut başına 512×512 blok. Çalışan sunucuda, 26.4 dünyasında ve çok büyük dünyada denenmedi.
  26.4'ün blok başına biyomlarında sıranın bloklarla aynı (Y, Z, X) olduğu varsayıldı.
- LZ4 yalnızca elle yazılmış küçük bir örnekle denendi.
- Üst zoom'un ilk isteği altındaki bütün karoları çizer. Zoom 5 bin karo demektir; büyük dünyada
  servis bunları önceden, arka planda istemeli.
- 1.13 – 1.15 ve 1.2 – 1.12 biçimleri yalnızca sentetik dünyada denendi. McRegion (1.2 öncesi) okunmaz.
- 1.12.2 ve öncesinde çit bağlantıları komşudan bulunur ama merdiven köşeleri düz kalır; kapının iki
  yarısı bölüm sınırına (y 16'nın katı) denk gelirse yönü varsayılan olur. `places` orada boş döner:
  yapılar chunk'ta değil `data/*.dat` içindedir.
- 1.18 öncesinde modların eklediği biyomlar ova renginde çizilir: numaraları dünyaya göre değişir.
- Nether'da tavanın altındaki ilk 8 bloktan yüksek boşluğun zemini çizilir; tavanın üstündeki
  yapılar ve alt kattaki mağaralar görünmez.
- Zoom 0'da gölge en çok 8 blok uzar. Veri paketiyle eklenen boyutlar okunmaz.
- 2B haritada çit, sarmaşık, ray gibi ince bloklar yöne bakmadan aynı desenle çizilir.
- 3B'de dokular yokken çimen bloğunun yanı düz topraktır ve bazı eşyalar (kazan, huni) tam küptür.
