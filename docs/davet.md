# Arkadaşını çağır

Sunucuya nereden girileceği ve modemde kapı açmak. Dış adres hiçbir internet hizmetine sorulmaz; her şey bu bilgisayardan ve modemden öğrenilir.

**Gerçek modemde denenmedi.** Kod UPnP belirtimine göre yazıldı ve sahte modemle sınandı. Modemler belirtimden sapar; ilk gerçek denemelerde burası güncellenmeli.

## Ev adresi

Ağ kartları okunur, dışarıya paket gitmez. VPN, sanal makine ve kapsayıcı kartları adından ve kart numarasından tanınıp elenir. Modem bir karttan yanıt verdiyse o kart kesin sayılır. Yalnız VPN varsa adres boştur.

## Kapı

Varsayılan kapalıdır, yalnız kullanıcı isteyince (`OpenGate`) açılır. İstek kalıcıdır: sunucu açılınca açılır; kapanınca, silinince, servis kapanınca kapatılır.

| Oyun | Açılan |
|---|---|
| Minecraft | Oyun portu, TCP |
| Rust | Oyun ve sunucu listesi portu, UDP |

Yönetim kapıları (WebRCON, Minecraft'ın yönetim protokolü) hiçbir zaman açılmaz. Rust+ kullanıcı onu ayrıca açtıysa açılır (docs/rust.md, "Rust+").

- **Süre:** Bir saatlik açılır, yarım saat kala yenilenir. Servis çökerse modem kendisi kapatır. Süre kabul etmeyen modemde (hata 725) süresiz açılır, `kapilar.json`'a yazılır ve servis yeniden açılınca kapatılır. Servis bir daha hiç açılmazsa o modemde kapı açık kalır.
- **Denetim:** Beş dakikada bir. Modem yeniden başlayıp kuralı unuttuysa yeniden açılır. Yanıt vermeyen modem dakikada bir aranır.
- **Ağ değişince:** On saniyede bir kartlara bakılır; adres değiştiyse modem baştan aranır.
- **Başkasının kuralı:** Port başka bir cihaza ayrılmışsa dokunulmaz, `Refused` döner. Kurallarımızın adı `SliceGame <imza>`'dır; imza kuruluma özeldir, evdeki iki SliceGame birbirininkini kapatmaz. Kullanıcının bu bilgisayara elle yazdığı kural varsa kapı açık sayılır ama silinmez.
- **Birden çok modem:** İnternet adresi olan seçilir.
- **`Shared`:** Modemin dış adresi özelse ya da 100.64.0.0/10 içindeyse. Sağlayıcı ortak adres veriyordur (CGNAT) ya da ikinci bir modem vardır; port açmak yetmez. Sağlayıcıdan gerçek IP istenebilir.
- **`Open` ne demek değil:** Modem kuralı yazdı demektir. Dışarıdan girilebildiği denenmez.

NAT-PMP ve PCP yok: modemin adresini bilmek ister, onu da işletim sisteminden okumak gerekir. Çoğu ev modemi UPnP bilir; eski Apple AirPort'lar bilmez.

## Güvenlik duvarı

Kural eklenmez, yönetici izni ister. Windows, sunucu ilk açılınca Java (ya da Rust sunucusu) için "Erişime izin ver" diye sorar. İptal edilirse kapı açık olsa da kimse giremez; Windows Güvenlik Duvarı'nda o programa izin verilmelidir. macOS'ta duvar açıksa benzeri sorulur, Linux'ta `ufw` gibi bir duvar varsa port elle açılır.

macOS 15'ten beri ayrıca "yerel ağdaki aygıtları bul" izni sorulur; modem araması bu izni ister. Reddedilirse modem bulunamaz (`NoAnswer`). İzin penceresindeki açıklama paketin `Info.plist` dosyasındaki `NSLocalNetworkUsageDescription` satırından gelir. Mac'te denenmedi.

## Modeme güvenilmez

Aynı ağdaki her cihaz modem gibi yanıt verebilir.

- Yalnız aynı yerel ağdaki, özel adresli cihazın yanıtına bakılır.
- Tanım ve denetim sayfası, yanıtı gönderenin kendi adresinde değilse açılmaz. Yönlendirme izlenmez, vekil sunucu kullanılmaz.
- En çok 8 cihaz, sayfa başına 256 KB, istek başına 5 saniye.
- Varlık tanımlayan XML okunmaz.
- Dış adres ve kart numarası günlüğe yazılmaz.
- Yine de ağdaki kötü niyetli bir cihaz kendini modem gibi gösterip yanlış dış adres söyleyebilir ya da kapıyı açtım diyebilir. Sunucunun kendisine bundan zarar gelmez.

Kodun kendisi yazıldı, hazır bir kütüphane (`igd-next`) kullanılmadı: bu denetimler onda dışarıdan verilemiyor.
