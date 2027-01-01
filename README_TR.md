# CC Switch AutoHi

[English](README.md) | [简体中文](README_ZH.md) | [繁體中文](README_ZH-TW.md) | [日本語](README_JA.md) | [한국어](README_KO.md) | Türkçe | [Русский](README_RU.md) | [Deutsch](README_DE.md) | [Português-BR](README_BR.md) | [Changelog](CHANGELOG.md)

**4.0.67 · AutoHi.1 · Windows x64** · [AutoHi kaynak kodu (autohi dalı)](https://github.com/baituoo/cc-switch-autohi/tree/autohi)

AutoHi, [CC Switch v4.0.67](https://github.com/farion1231/cc-switch/blob/v4.0.67/README_TR.md) temel alınarak oluşturulmuş, bakımı baituoo tarafından bağımsız olarak yürütülen gayriresmî bir çatallamadır. CC Switch ekibi veya OpenAI tarafından onaylanmamıştır.

**Yükseltmeden önce**  Ortak veri klasörünü yedekleyin. 4.0.67 ve 4.0.66 aynı veritabanı sürümünü (32) kullanır. 8.3.0 sürümünden yükseltirken veritabanı 31’den 32’ye yükseltilir. 8.3.0 sürümüne dönmek için eski yedek gerekir. Görevleri sürdürmek için Codex ve Oturumlar açık kalmalıdır.

## Özellikler

- Kota yenilendiğinde gönderilecek mesajı tek tek veya toplu olarak ayarlayın. Geçici mesajlar için modeli ve akıl yürütme düzeyini seçebilirsiniz. Seçili sohbetler Codex masaüstü uygulamasının ayarlarını ve izinlerini kullanır. “Yalnızca bir kez gönder” açıksa görev başladıktan sonraki yenilemelerde arka planda `hi` gönderilir.
- **Boştayken bu hesaba geç**　İki hesapta da otomatik geçişi etkinleştirin ve mevcut hesapta yeniden başlatmaya izin verin. Görevler ve kuyruk bitince AutoHi varsayılan hesabı değiştirip Codex’i yeniden başlatır. Oturum açık kalır.
- Kota tükendiğinde AutoHi otomatik olarak hesap değiştirebilir ve Codex masaüstü uygulamasını yeniden başlatabilir. Sohbetleri sürdürme seçeneğini açarsanız kota nedeniyle kesintiye uğrayan sohbetler sırayla devam eder. Varsayılan devam mesajını (`继续`) değiştirebilirsiniz.
- Beş saatlik kotası en fazla kalan hesap seçilir. Eşitlikte daha erken sıfırlanan hesap tercih edilir. Yetkilendirme merkezinde mevcut doğrudan bağlantı hesabını, geçiş hedefini, kurtarma kuyruğunu ve hata nedenlerini görebilirsiniz.

## Kurulum ve kullanım

1. Kurulum ve güncellemeler için dosyaları [AutoHi sürümleri](https://github.com/baituoo/cc-switch-autohi/releases) sayfasından elle indirin. Henüz bir paket yayımlanmadıysa [derleme kılavuzunu](docs/AUTOHI_RELEASE.md) izleyerek kaynak koddan derleyebilirsiniz.
2. Paketler dijital olarak imzalanmamıştır. İndirdiğiniz dosyanın SHA-256 değerini `SHA256SUMS.txt` ile karşılaştırın. Ardından MSI dosyasını çalıştırın veya ZIP arşivini çıkarıp `cc-switch.exe` dosyasını açın.
3. Yetkilendirme merkezinde Codex hesaplarınızı ekleyin. Otomasyonu etkinleştirmeden önce mesajı ve gönderileceği sohbeti kontrol edin. Ayrıntılar için [kullanım kılavuzuna](docs/AUTOHI.md) (Basitleştirilmiş Çince) bakın.

## Veriler ve izinler

Taşınabilir sürüm dâhil tüm AutoHi sürümleri, yerel ayarları özgün CC Switch ile paylaşır. Önce ayarlarınızı yedekleyin ve iki uygulamayı aynı anda çalıştırmayın. Sohbet seçmezseniz her hesap arka planda mesaj gönderebilir. Bir sohbet seçerseniz gönderen hesap, masaüstü uygulamasındaki etkin hesapla aynı olmalıdır.

Otomatik mesajlar kotanızdan düşer. Hesap değişikliğinden sonra bir sohbeti sürdürdüğünüzde önceki konuşmanın içeriği yeni hesaba aktarılabilir. Masaüstü uygulamasının araçları, mevcut izinler kapsamında dosyaları değiştirebilir. Yalnızca erişim yetkiniz olan hesapları ve projeleri kullanın. Hizmetin kullanım koşullarına uyun.

## Lisans ve geri bildirim

[MIT lisansı](LICENSE) geçerlidir. [Gayriresmî sürüm açıklamasını ve teşekkürleri](NOTICE.md) inceleyin. Bu sürümle ilgili sorunları [AutoHi Issues](https://github.com/baituoo/cc-switch-autohi/issues) üzerinden bildirmeden önce erişim belirteçlerini, hesap bilgilerini ve özel yazışmaları kaldırın.
