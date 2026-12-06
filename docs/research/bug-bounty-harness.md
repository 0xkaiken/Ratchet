# Bug bounty için çalışma düzeni

**Kontrol tarihi** 12 Kasım 2026

Web bug bounty’ye başlamak için özel bir harness kurmak gerekmiyor. PortSwigger’ın başlangıç yolu ücretsiz Web Security Academy ve Burp Suite Community Edition ile ilerliyor. Bu bağlamda harness, tarayıcı ve HTTP proxy’siyle yaptığın çalışmayı, program kapsamını, oturum notlarını ve raporları bir arada tutan düzen olabilir. [Web Security Academy](https://portswigger.net/web-security/), [Burp Suite Community Edition](https://portswigger.net/burp/communitydownload)

## Araştırmacılar nasıl çalışıyor?

- **Robin**, Intigriti röportajında Burp Suite’i ana aracı olarak anlatıyor. Geri dönmek istediği gözlemleri kısa notlarla, geniş kapsamlı programlarda bazen Markdown’la kaydediyor. [Robin röportajı](https://www.intigriti.com/researchers/blog/hacker-spotlight/bug-business-6-get-to-know-robin-intigritis-top-hacker-in-q1)
- **Stefan Goossens (G0053)**, Caido ve kendi barındırdığı bir not aracı kullanıyor. Farklı cihazlardan aynı çalışma alanına dönüyor ve aklına gelenleri sesli notla yakalıyor. [Stefan Goossens röportajı](https://www.intigriti.com/researchers/blog/hacker-spotlight/marketer-by-day-bug-hunter-by-night-interview-with-stefan-goossens)
- **Brandyn (gr3pme)**, uygulama veya API başına not tuttuğu bir Notion şablonu kullanıyor. Gün sonunda işe yarayan ve yaramayan denemeleri özetlemek, bir sonraki oturumda kaldığı yeri bulmasını kolaylaştırıyor. [Critical Thinking, bölüm 145](https://www.criticalthinkingpodcast.io/episode-145-gr3pmes-secret-bug-bounty-note-taking-methodology/)

## AI nerede kullanılıyor?

Bugcrowd’un 2026 araştırmasında, platformundaki 2.000’den fazla anket yanıtına göre katılımcıların %82’si iş akışında AI kullanıyor. Oran, öğrenme ve veri analizi dahil geniş bir kullanım alanını kapsıyor. Özel ajan altyapısının ne kadar yaygın olduğunu bu anketten çıkaramıyoruz. [Inside the Mind of a Hacker 2026](https://www.bugcrowd.com/wp-content/uploads/2026/01/Inside-the-Mind-of-a-Hacker-2026.pdf)

GitHub Bug Bounty, kapsamı ve raporun kanıtlarını gözden geçiren bir ajan becerisi yayımlıyor. Intigriti ise rapor taslağını programın kapsam dışı maddelerine göre kontrol eden bir asistan sunuyor. HackerOne ve Bugcrowd, AI destekli bulguların insan tarafından doğrulanmasını istiyor. Intigriti ayrıca AI’ın ne zaman ve nasıl kullanıldığının raporda belirtilmesini istiyor. Her programın kendi otomasyon ve trafik kurallarını kontrol etmek gerekiyor. [GitHub Report Quality](https://bounty.github.com/report-quality), [Intigriti rapor kılavuzu](https://kb.intigriti.com/en/articles/5379086-how-to-write-and-submit-a-good-report), [HackerOne kuralları](https://www.hackerone.com/policies/code-of-conduct), [Bugcrowd kuralları](https://www.bugcrowd.com/resources/hacker-resources/code-of-conduct/), [Intigriti kuralları](https://kb.intigriti.com/en/articles/5247238-community-code-of-conduct)

## Başlangıç düzeni

PortSwigger Academy’de HTTP, oturum, kimlik doğrulama ve erişim kontrolü temelleriyle başla. Bir laboratuvar çalışmasını rapor formatında yaz. Ardından kuralları açık ve ürünü anlaşılır tek bir yetkili program seç. Burp Community’nin proje oturumu bellekte kaldığı için, sonraki oturumda ihtiyaç duyacağın notları ayrı tut. [Academy başlangıç rehberi](https://portswigger.net/web-security/getting-started), [Burp proje dosyaları](https://portswigger.net/burp/documentation/desktop/projects), [HackerOne rapor rehberi](https://docs.hackerone.com/en/articles/8475116-quality-reports)

| Dosya | İçerik |
| --- | --- |
| `scope.md` | Resmî program bağlantısı, son kontrol tarihi, kapsam içi ve dışı varlıklar, test hesabı ve trafik kuralları |
| `journal.md` | Oturum tarihi, incelenen özellik, gözlem, sonuç ve geri dönülecek konu |
| `report.md` | Başlık, etkilenen varlık, beklenen ve gözlenen davranış, bulgunun doğrulanmasına yetecek açıklama, gösterilen etki ve hassas bilgileri temizlenmiş kanıt |

AI eklemek istersen önce yayınlanmış kuralları özetlemek, hassas bilgileri temizlenmiş notları düzenlemek ve raporun anlatımını gözden geçirmek için kullan. Kapsam kararını güncel program metninden kontrol et ve teknik iddiaları kanıtla karşılaştır. [HackerOne rapor rehberi](https://docs.hackerone.com/en/articles/8475116-quality-reports), [Intigriti rapor kılavuzu](https://kb.intigriti.com/en/articles/5379086-how-to-write-and-submit-a-good-report)

## AI politikaları ve araştırmacı kayıtları

12 Kasım 2026 itibarıyla incelenen platformlarda tüm programları kapsayan koşulsuz AI izni doğrulanamadı. Araştırmacının doğruladığı bulgular için AI desteğini platform genelinde kabul eden veya belirli programlarında açıkça tanımlayan seçenekler aşağıda.

| Platform | Doğrulanan politika | Araştırmacı hesabı |
| --- | --- | --- |
| HackerOne | Araştırma ve rapor hazırlamada AI desteğini açıkça kabul ediyor. İnsan doğrulaması ve ilgili programın kapsam, otomasyon ve trafik kuralları geçerli. [Davranış kuralları](https://www.hackerone.com/policies/code-of-conduct) | [Kayıt](https://hackerone.com/users/sign_up) · [Kayıt rehberi](https://docs.hackerone.com/en/articles/8365247-create-an-account) |
| Bugcrowd | Araştırma ve raporlamada GenAI kullanımı, gizliliğin korunması ve araştırmacının bulguyu elle doğrulaması koşuluyla kabul ediliyor. On-demand MBB hariç yönetilen bounty programlarına rapor göndermeden önce kimlik doğrulaması gerekiyor. [AI politikası](https://docs.bugcrowd.com/researchers/onboarding/ai-privacy-security/) · [Kimlik doğrulaması](https://docs.bugcrowd.com/researchers/managing-account/account-settings/verifying-your-identity/) | [Kayıt](https://login.hackers.bugcrowd.com/signin/register) · [Kayıt rehberi](https://docs.bugcrowd.com/researchers/onboarding/researcher-onboarding/) |
| Intigriti | Öğrenme, analiz ve rapor kalitesini iyileştirmek için AI kullanımına izin veriyor. Bulguyu bizzat doğrulamak ve gönderimde AI’ın ne zaman ve nasıl kullanıldığını belirtmek gerekiyor. [Davranış kuralları](https://kb.intigriti.com/en/articles/5247238-community-code-of-conduct) | [Kayıt](https://login.intigriti.com/account/register) |
| YesWeHack | Doğrulanmış bulgular için AI ile rapor hazırlama ve inceleme aracı yayımlıyor. Doğrulanmamış AI çıktısıyla rapor spam’i kuralları ihlal ediyor. Rapor göndermek için kimlik doğrulaması gerekiyor. [Davranış kuralları](https://helpcenter.yeswehack.io/en/articles/396541-platform-code-of-conduct) · [Rapor aracı](https://www.yeswehack.com/learn-bug-bounty/triager-grade-reports-claude-code) · [Kayıt ve kimlik doğrulama](https://helpcenter.yeswehack.io/en/articles/608026-how-to-become-a-yeswehack-hunter) | [Kayıt](https://yeswehack.com/auth/register) |
| HackenProof | Program bazında değişiyor. ICP, AI destekli rapor hazırlamayı açıklama ve kişisel doğrulama şartıyla kabul ediyor. ADI Foundation raporun araştırmacının kendi ifadeleriyle yazılmasını istiyor. [ICP kuralları](https://hackenproof.com/programs/internet-computer-protocol-icp/) · [ADI Foundation kuralları](https://hackenproof.com/programs/adi-foundation-smart-contracts.md) | [Kayıt](https://dashboard.hackenproof.com/register) |
| Immunefi | Web3 odaklı. Platform, gerekli etki bilgisi eksik AI raporlarını yasaklıyor. Money on Chain / RIF programı AI desteğini açıkça kabul ediyor ve doğrulanabilir kanıt istiyor. [Platform kuralları](https://immunefi.com/rules/) · [Örnek program](https://immunefi.com/bug-bounty/moneyonchain/information/) | [Kayıt](https://bugs.immunefi.com/signup) |

Microsoft’un kendi bounty programları için MSRC araştırmacı portalı var. Microsoft, AI kullanımını teşvik ediyor ve her gönderimde doğru teknik analiz ile kanıt istiyor. Mevcut Microsoft veya Google hesabıyla oturum açılabiliyor. [MSRC rapor politikası](https://www.microsoft.com/en-us/msrc/blog/2026/10/introducing-complete-and-not-complete-report-assessments-across-microsoft-bounty-programs) · [Hesap seçenekleri](https://www.microsoft.com/en-us/msrc/msrc-researcher-resource-center) · [Araştırmacı portalı](https://msrc.microsoft.com/create-report)
