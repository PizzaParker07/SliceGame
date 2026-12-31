# slice-rustmap

Rust oyununun `.map` dosyasından kuşbakışı harita karosu üretir. Yalnızca dosya okur: ağ, süreç ve
oyunun kendisi gerekmez.

![3000 metrelik gerçek haritadan örnek](../../docs/gorseller/rustmap-ornek.jpg)

## Karo

```rust
let map = RustMap::open("server/koy/proceduralmap.3000.777.291.map", "cache/koy")?;
let png = map.tile(0, -1, 0);   // Option<Vec<u8>>; zoom 0'da 128×128 metre, 512×512 PNG
let [x0, z0, x1, z1] = map.area(); // metre, denizle birlikte
let en_uzak = map.max_zoom();   // bütün alanın dört karoya sığdığı zoom
```

- Düzen Minecraft'ınkiyle aynıdır. **Karoda z güneye artar**, oyunda ve `MapFile`'da kuzeye.
- Deniz dünyanın dışında en az 1024 metre sürer. `area()` dışındaki karo `None`'dur.
- `RustMap` birden çok iş parçacığından aynı anda çağrılabilir. Çağrılar beklemelidir.
- Harita temizlikte (wipe) değişir, başka zaman değişmez: `refresh` yoktur, yeni dosya yeniden açılır.
  `open` önbellekteki eski haritanın karolarını siler. Aynı klasörü iki açık harita paylaşmamalı.
- Her zoom doğrudan çizilir, alt karoları beklemez.

Hız (4000 metre, tek iş parçacığı, 4 çekirdekli bulut makinesi, yanda Rust sunucusu açıkken): açılış
0,55 sn, karo medyan 36 – 51 ms, en uzun 69 ms, bellek en çok 348 MB.

### Neyi gerçek, neyi simge

- Gerçek: arazi, su, zemin türü, yol, nehir, elektrik direkleri; kaya, uçurum ve buzların yeri,
  yönü ve ölçeği.
- **Tek tek ağaçlar bizimdir.** Dosyada ağaç yoktur; orman zeminine dağıtılır. Ormanın yeri doğru,
  ağacın yeri değildir.
- Kayaların boyu ve biçimi kabacadır, oyunun modeli okunmaz.
- Önemli yerlerin yalnızca zemini vardır; binaları dosyada yoktur.
- Yer üstü rayı küçük haritalarda olmaz: 1500, 3000 ve 4000 metrede yoktu, 4500 metrede vardı ve
  çizimi orada denendi.

### Oyunun kendi haritasıyla (`world.rendermap`) farklar

- Oyununki metrede 1 nokta, bizimki yakında 4 nokta. Bizde ağaç, kaya, tel, yol şeridi vardır.
- Kıyı, nehir, yol, kar ve orman sınırları üst üste gelir. Bazı nehir ağızlarındaki düz çizgi oyunun
  arazisindedir, onun haritasında da görünür.
- Oyun taşlık zemini camgöbeği boyar, biz gri: orada su varmış gibi duruyordu.
- Ormanımız daha koyu, denizimiz daha mavi ve kıyısı açıktır. Bizde kaya gölgeleri dağları daha
  kalabalık gösterir.

## İnşaat yasağı katmanı

```rust
let ust = map.no_build(0, -1, 0);      // Option<Vec<u8>>, karonun üstüne konacak saydam PNG
let tam = map.no_build_complete();     // false ise ekranda "yaklaşık" denmeli
```

![Liman ve deniz feneri: önceki çizim, bugünkü, oyunun kendi yanıtı](../../docs/gorseller/rustmap-yasak.jpg)

- Yasak topolojide yazmaz: önemli yerlerin çevresindeki görünmez engellerden gelir (limanda 250 metre
  yarıçap). Ölçüleri `src/engeller.txt` içindedir; yerleri haritadaki prefab'lardan okunur.
- **Yasak suda da sürer.** Temelin su derinliği kuralı yoktur (2638'in temel prefab'ında yalnız zemin
  denetimleri var). Suda iki yere bakılır: dibe, çünkü temel oraya oturur; yüzeye, çünkü oyun suda duran
  oyuncuya "… yakınına inşa edilemez" derken buna bakar. Kare sınırının dışındaki petrol kuleleri de
  gösterilir. 31 Aralık 2026'ya kadar 1,5 metreden derin su boş bırakılıyordu; bu bizim yanlış
  varsayımımızdı ve deniz fenerinin çevresini gizliyordu.
- Temel 2,8 metrelik küptür, üst yüzü zemindedir. Ortasının ve dört köşesinin 2,5 metre yakınında yol ya
  da ray olmamalı (`TestPlacingCloseToRoad`).
- Gerçek sunucularda, oyunun kendi işlevleriyle (`DeployVolume.Check`, `TestPlacingCloseToRoad`,
  `IsBuildBlockedByMonument`) 2 – 4 metrede bir sınandı. "Eksik": oyunun yasakladığı ama haritanın
  göstermediği yer. 3800-5150 hem tabloya hem önceki sınamalara girmemiş bir haritadır.

  | Boy-tohum | Karada eksik | Suda eksik | Kare dışı denizde eksik | Hepsi | Fazla gösterilen |
  |---|---|---|---|---|---|
  | 1500-12345 | %0,6 → 0,5 | %93,7 → 1,6 | %100 → 0,3 | %54,1 → 1,1 | %0,3 |
  | 3000-777 | %2,5 → 0,7 | %91,7 → 0,9 | %100 → 0,0 | %28,2 → 0,7 | %0,1 |
  | 3500-31415 | %3,4 → 1,7 | %84,8 → 1,2 | %100 → 0,5 | %20,7 → 1,6 | %0,2 |
  | 4000-2024 | %3,8 → 1,6 | %87,1 → 1,4 | %100 → 0,5 | %18,4 → 1,6 | %0,2 |
  | 4500-90210 | %7,5 → 2,1 | %88,7 → 1,0 | %100 → 0,7 | %20,9 → 2,0 | %0,4 |
  | 3800-5150 | %3,5 → 1,7 | %89,5 → 1,4 | %100 → 0,8 | %19,8 → 1,6 | %0,2 |

- Kalan eksik: dosyada olmayan, sunucunun açılırken kurduğu şeyler (su altı laboratuvarının koridorları,
  deniz altındaki tüneller, odun yığınları) ve ızgaranın kenar payı. Gerçek oyuncuyla temel koyarak
  denenmedi.
- Yoktur: hurda yığını, dalış noktası gibi yer değiştirenler (sınamada sayılmadı); oyuncuların dolapları;
  zeminin eğimi ya da kayaya girme gibi öteki kurma kuralları.
- Tabloda olmayan önemli yer varsa (oyuna yeni eklenen, elle yapılmış harita)
  `no_build_complete()` `false` döner ve o yerin yalnızca düzlenmiş zemini gösterilir. Bugün eksik olan
  tek kara türü `desert_military_base_d`. Oyun güncellenince tablo yeniden ölçülmelidir.

## Harita ızgarası

Oyunun `MapHelper` işleviyle 1500, 3000, 3500 ve 4000 metrede 404'er noktada karşılaştırıldı, hepsi tuttu.

- `n = floor(boy / 146.28572 + 0.001)`, hücre kenarı `floor(boy / n)` metre.
- Sol üst (kuzeybatı) köşe A0'dır. Harf doğuya (Z'den sonra AA), sayı güneye ve sıfırdan ilerler.

## 3B arazi

```rust
let uzak = map.far(-1, 0);             // Option<Piece>; adresi zoom 0 karosununki, 128×128 metre
let yakin = map.solid(-4, 0);          // Option<Piece>; konumun 32'ye bölümü, 32×32 metre
let zemin = map.ground(-1, 0);         // uzak parçaya giydirilecek karo: ağaç, kaya ve tel yok
let doku = slice_rustmap::atlas();     // 32×16 PNG, bütün haritalarda aynı
```

![slice-3d ile çizilmiş, zemin karosu serili hâli](../../docs/gorseller/rustmap-3b.jpg)

![Önemli yerlerin siluetleri](../../docs/gorseller/rustmap-siluet.jpg)

- Biçim `slice_proto::solid`; bir metre bir bloktur (1/16 birim).
- Arazi eğik dörtgenlerdir (uzakta 4, yakında 2 metre), köşeleri gerçek yüksekliktedir. Yamacın ışığı
  köşe rengine pişirilir, güneş dönünce dönmez.
- `spare` 3: bu yüze `ground` karosu serilir. Yakın ve uzak parçanın arazisinde ve yollarında vardır.
  Karo gelene kadar ve karonun dışına taşan yerde `tint` görünür.
- `uv` malzemeyi söyler: `[2, 8]` kaya, `[4, 8]` yaprak ve çalı, `[8, 8]` ötekiler. Üçü de atlasta
  beyazdır; dokuyu çizen taraf katar.
- Yol ve ray ayrı şerittir; düğümü zeminden yüksekse köprü olur.
- Ağaç, kaya ve buz `src/models.rs` içinde sayılardan üretilir, oyunun modeli değildir. Türü biyom
  seçer: çam, yapraklı, huş, yağmur ormanı ağacı, palmiye, kaktüs, çalı. Yerleri ve yarıçapları 2B
  karodakilerle aynıdır (`src/scatter.rs`). Kayanın yeri, yönü ve ölçeği gerçek, biçimi bizimdir.
- Tanınan yerlerin kaba silueti vardır (`src/landmarks.rs`): kubbe, uydu çanakları, deniz feneri, iki
  petrol platformu, elektrik santrali, fırlatma alanı, havaalanı, dev ekskavatör, iki büyük liman.
  Biçimler bizim çizimimizdir; büyük yapıların yeri ve yüksekliği gerçek sunucudan ölçüldü. Fırlatma
  alanında ayakta roket ölçülmedi, çizilmedi. Öteki önemli yerler boştur.
- Arazi ve su 32 metrelik kareleri aşmaz; yol, ağaç ve kaya birkaç metre taşabilir.
- Boy ve süre (1500 – 4500 metrelik dört harita, bütün parçalar, tek iş parçacığı): uzak parçanın
  %90'ı en çok 130 KB, en büyüğü 330 KB (sık orman); yakın parçanın en büyüğü 208 KB. Örme medyanı
  0,4 ms'den az, en uzunu 10 ms. Ölçmek için `examples/parca.rs`.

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
- Deniz seviyesinin altındaki her yer deniz değildir: fırlatma rampasının çukuru oyunda kurudur.
  Yalnızca deniz topolojisine bağlı alçak yerler su sayılır.
- Prefab kimliği, yolun MD5'inin ilk dört baytıdır: `world.monuments`'taki 18 yolun 18'i tuttu.
- **Ağaçlar ve cevherler dosyada yoktur**: sunucu onları açılınca diker. "Decor" prefab'ları kaya ve
  benzeridir.
