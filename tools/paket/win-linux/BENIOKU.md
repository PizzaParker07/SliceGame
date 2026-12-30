# Windows deneme paketini Linux'ta yapmak

GitHub'ın Windows makinesi olmadan, Microsoft'un aracı ya da SDK'sı kullanılmadan:

```bash
tools/paket/win-linux/yap.sh
```

Çıktı `target/paket/SliceGame-<sürüm>-deneme-windows-x64.zip`. x86_64 Linux, rustup, `cc`, `curl`, `xz` ve `python3` ister; gerisini kendisi indirir (`target/win-linux/`).

**Bu yolla yapılan paketin gerçek Windows'ta açıldığı henüz görülmedi.** Bu yüzden adında "deneme" vardır, `OKU.txt` de bunu en başta söyler. Pencere Linux'ta sınanamaz: Wine'da `icuuc.dll` ve Direct Manipulation yoktur, gerçek Windows'ta çalışan 0.1.2 de orada açılmaz. Asıl paket Actions'ta yapılır.

## Nasıl çalışır

- **Araç sabittir:** llvm-mingw 20261215, SHA-256 özetiyle. Hedef `x86_64-pc-windows-gnullvm`.
- **DirectX çizim kodları** `tools/windows/shaders` içindeki hazır dosyalardır; Linux'ta derlenmezler.
- **Simge ve sürüm bilgisi** `crates/slice-app/build.rs` ile, manifest GPUI ile gömülür.
- C kitaplığı Windows 10'la gelen `api-ms-win-crt-*` dosyalarından kullanılır. Actions paketinde programın içindedir.

## Denetim

Karşılaştırma ölçüsü 0.1.2'dir: Actions'ta yapıldı ve gerçek Windows'ta açıldı. Her pakette zorunludur, düşerse zip çıkmaz.

- **Derlemeden önce** (`denetle.py kodlar`): 16 çizim kodu 0.1.2'dekiyle bayt bayt aynı ve GPUI'nin çizim kaynağı değişmemiş (`cizim-kodlari.txt`). GPUI yenilenince burada durur; `tools/windows/README.md`'ye göre yeniden derleyip gerçek Windows'ta deneyin, sonra özetleri güncelleyin.
- **Derlemeden sonra** (`denetle.py programlar`): 0.1.2'nin istemediği DLL ya da işlev yok (`cagrilar.txt`), 16 kod programın içinde, simge, sürüm ve manifest gömülü. Manifest olmazsa `TaskDialogIndirect` bulunmaz ve program hiç açılmaz.
- **Pakette** (`icerik.py`): oyunların dosyası yok.

## Yeni bir çağrı çıkarsa

Denetim "listede olmayan çağrı" der. Microsoft'un belgesinde o işlevin Windows 10'da ve o DLL'de olduğunu gör, `cagrilar.txt`'de DLL'in altına nedeniyle ekle: `  IslevAdi  Windows 8, learn.microsoft.com/...`.
