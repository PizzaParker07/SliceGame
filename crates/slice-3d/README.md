# slice-3d

Dünyanın 3B görünümü: `slice_proto::solid::Piece` parçalarını ve atlası alır, kendi iş parçacığında wgpu ile çizer, kareyi BGRA olarak belleğe verir. Pencereyi, ağı ve oyunun dosyalarını bilmez. Kullanımı `src/lib.rs` başındadır.

![Gündüz](ornekler/gunduz.jpg)
![Gece](ornekler/gece.jpg)
![Uzak görünüm](ornekler/uzak.jpg)
![Su](ornekler/yansima.jpg)
![Nether kesiti](ornekler/nether-kesit.jpg)

Resimlerdeki dünya ve dokular `examples/demo` içinde üretilir; oyuna ait bir şey yoktur.

| Dosya | İşi |
|---|---|
| `viewer.rs` | Arayüzün gördüğü yüz, çizim döngüsü |
| `camera.rs` | Uçma, dönme, takip, iniş; ekran ile dünya arası |
| `guard.rs` | Kamera yerin içine girmesin: üstüne kalkma, önüne gelme, duvarda kayma |
| `people.rs`, `crowd.rs` | Oyuncular: Minecraft gövdesi, yürüyüş; ekran kartı tarafı |
| `human.rs` | Rust oyuncusu: kodla örülen insan gövdesi, giydikleri (`Wear`) |
| `scene.rs` | Köşeleri paketleme, çizim öbekleri, imleç için dolu bloklar |
| `render.rs`, `shaders/` | Ekran kartı geçişleri |
| `shadow.rs`, `sky.rs`, `detail.rs`, `atlas.rs` | Gölge basamakları, hava, kalite, atlasın küçük kopyaları |

## Örücüden beklenen

- Atlas 16 piksellik karelere hizalıdır.
- `clear` içindeki su `spare = 1` taşır. Taşımazsa boyanmış (tint'i beyaz olmayan) yüz su sayılır.
- Işık yayan bloğun yüzleri `spare = 2` taşır ya da blok ışığı 15'tir; ışıma buna bakar.
- `spare`'in yalnızca alt iki biti okunur.

## Oyuncular

![Sıra](ornekler/oyuncular.jpg)
![Köy](ornekler/oyuncular-koy.jpg)

- `set_people(liste)`: gövde oyunun ölçüsünde (1,8 blok), kendi 64×64 görünümü ve dış katmanıyla. Görünümü olmayana kodla çizilen sekiz sade kıyafetten biri düşer. `wear` verilen kişi insan gövdesiyle çizilir (Rust); örneği `insan` adıyla: `… --example oyuncular -- <klasör> insan`.
- Konum bir iki saniyede bir gelse de yürüyüş aralıksızdır. 8 bloktan uzak **ve** saniyede 9 bloktan hızlı sıçrama ışınlanmadır: yalnızca uzaklığa bakılsa iki saniyede bir bildirilen koşucu da ışınlanırdı.
- Bloğun arkasında kalan yarı saydam siluetle görünür; `picked` olanın çevresinde açık bir çizgi vardır.
- Hepsi tek gövdenin çoğaltılmasıdır. Gölgeleri ayrı, küçük bir haritadadır; dünyanın gölgesi yürüyen biri yüzünden yeniden çizilmez.
- Ad etiketi için yer `person_at(id)`'dedir, ekrandaki gövdeyle aynı andandır.
- İlk oyuncu gelene kadar bir şey ayrılmaz.

## Giydirme (Rust arazisi)

![Karosuz ve karolu](ornekler/giydirme-once-sonra.jpg)

- `put_drape(x, z, resim)`: 128 metrelik zemin karosu (`slice-rustmap`'in `ground`'ı), adresi `put_far` ile aynı. `spare = 3` yüzlere serilir, yakın parçada da. `wanted_drapes()` eksikleri söyler; yaklaşılan yeri tam boy için yeniden isteyebilir.
- Bellek sabittir: 256 yarı boy ve 48 tam boy karo, ~157 MB ekran kartı belleği. İlk karoya kadar ayrılmaz.
- Düz renkli yüzün (`spare` 0) malzemesi `uv[0]`'dadır: 2 kaya (üç eksenli taş, yosun ve kar geçişi), 4 yaprak, ötekiler düz. Yalnızca içinde giydirilen yüz olan parçada okunur.
- Parçadan taşan yol şeridi de 3 olabilir; karonun dışındaki piksel kendi `tint`'iyle çizilir.
- Yakında karonun rengine göre ot, kum, kar ve taş dokusu üretilir; pikselden küçülen desen söner.

![Kıyı](ornekler/kiyi.jpg)

- Giydirilen dünyanın suyu denizdir: uzun dalga, kıyıya yürüyen köpük, sığda görünen dip. Derinlik çizilen dipten okunur.

## Bilinmesi gerekenler

- Kare alınmadan yenisi çizilmez. Ekranda su varsa ve `animate` açıksa saniyede en çok 30 kare su için çizilir.
- Kalite `Auto` iken ortanca kare süresi 24 ms'yi aşarsa düşer ve o basamağa bir daha çıkmaz.
- Ufuk: `put_far` ile gelen 128 blokluk kaba parçalar. Yakını yüklü 32 blokluk kare gizlenir, geçiş serpilerek olur. Görüş yarıçapı basamağa göre 384–1280 blok; `put_far` hiç çağrılmazsa yakın parçalar kadar.
- Hiç ışık almayan (mağara) yüzler Overworld'de 160 bloktan uzakta çizilmez.
- Kamera yüzeyin altına yalnızca açık bir ağızdan uçarak, oyuncuyu izleyerek ya da `set_ceiling` açıkken iner.
- `set_ceiling` üstü keser: Nether tavanı ve yer altındaki oyuncu için.

## Denemek

```
cargo run -p slice-3d --example snapshot -- <klasör> gunduz gece inis
cargo run --release -p slice-3d --example bench
cargo run --release -p slice-3d --example oyuncular -- <klasör>
cargo run --release -p slice-3d --example arazi -- <klasör> [dosya.map]
cargo run --release -p slice-3d --example dunya -- <dünya klasörü> <çıktı.png>
```

Ekran kartı yoksa: `apt install mesa-vulkan-drivers` ve `VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json`.
