use std::collections::{HashMap, HashSet};
use std::ops::Range;

use crate::settings_spec::{LABELS, Shown};

#[derive(Debug, Clone, Default)]
pub(crate) struct Doc {
	pub title: String,
	pub desc: String,
	pub page: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Tier {
	Partly,
	Anywhere,
	Words,
	Title,
	Problem,
	Exact,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Why {
	Own,
	Problem(&'static str),
	Word(String),
	OldName(&'static str),
}

#[derive(Debug, Clone)]
pub(crate) struct Hit {
	pub index: usize,
	pub tier: Tier,
	pub why: Why,
	inner: i32,
	popular: i32,
	by_page: bool,
}

impl Hit {
	pub(crate) fn listed(Index: usize) -> Hit {
		Hit { index: Index, tier: Tier::Exact, why: Why::Own, inner: 0, popular: 0, by_page: true }
	}
}

pub(crate) fn fold(s: &str) -> String {
	fw_core::entry::fold_case(s)
		.chars()
		.filter_map(|C| match C {
			'\'' | '’' | '‘' | 'ʼ' => None,
			'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' | 'ā' => Some('a'),
			'ç' | 'ć' | 'č' => Some('c'),
			'é' | 'è' | 'ê' | 'ë' | 'ē' => Some('e'),
			'ğ' => Some('g'),
			'í' | 'ì' | 'î' | 'ï' | 'ī' => Some('i'),
			'ñ' => Some('n'),
			'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ø' => Some('o'),
			'ş' | 'š' | 'ś' => Some('s'),
			'ú' | 'ù' | 'û' | 'ü' | 'ū' => Some('u'),
			'ý' | 'ÿ' => Some('y'),
			'ž' | 'ź' | 'ż' => Some('z'),
			_ => Some(C),
		})
		.collect()
}

fn is_sep(C: char) -> bool {
	C.is_whitespace()
		|| matches!(C, '?' | '!' | ',' | ';' | ':' | '"' | '“' | '”' | '„' | '«' | '»' | '(' | ')' | '[' | ']' | '{' | '}' | '<' | '>' | '|' | '/' | '\\' | '·' | '›' | '…' | '=' | '*' | '&' | '#' | '~' | '—' | '–')
}

fn pieces(Text: &str) -> Vec<(Range<usize>, String)> {

	let mut Out = Vec::new();
	let mut Start = None;
	let Push = |From: usize, To: usize, Out: &mut Vec<(Range<usize>, String)>| {
		let mut W = fold(&Text[From..To]);
		while W.len() > 1 && W.ends_with('.') && !W.ends_with("+.") {
			W.pop();
		}
		if W == "^" || W == "+" || W.chars().any(char::is_alphanumeric) {
			Out.push((From..To, W));
		}
	};
	for (I, C) in Text.char_indices() {
		if is_sep(C) {
			if let Some(s) = Start.take() {
				Push(s, I, &mut Out);
			}
		} else if Start.is_none() {
			Start = Some(I);
		}
	}
	if let Some(s) = Start {
		Push(s, Text.len(), &mut Out);
	}
	Out

}

pub(crate) fn tokens(Text: &str) -> Vec<String> {
	tokens_at(Text).into_iter().map(|(_, W)| W).collect()
}

fn tokens_at(Text: &str) -> Vec<(Range<usize>, String)> {

	let mut Out: Vec<(Range<usize>, String)> = Vec::new();
	let mut Glue = false;
	for (R, W) in pieces(Text) {
		if W == "+" {
			Glue = !Out.is_empty();
			continue;
		}
		match Out.last_mut() {
			Some((At, Last)) if Glue || Last.ends_with('+') || W.starts_with('+') => {
				if Glue {
					Last.push('+');
				}
				Last.push_str(&W);
				At.end = R.end;
			}
			_ => Out.push((R, W)),
		}
		Glue = false;
	}
	Out

}

#[derive(Debug, Default)]
struct Words {
	list: Vec<String>,
	joined: HashSet<String>,
}

fn words_of(Texts: &[&str]) -> Words {

	let mut W = Words::default();
	let mut Seen = HashSet::new();
	for Text in Texts {
		let Toks = tokens(Text);
		for Pair in Toks.windows(2) {
			W.joined.insert(format!("{}{}", Pair[0], Pair[1]));
		}
		for T in Toks {
			let Parts: Vec<&str> = T.split(['+', '-', '_', '.']).filter(|P| P.chars().any(char::is_alphanumeric)).collect();
			if Parts.len() > 1 {
				W.list.extend(Parts.iter().map(|P| P.to_string()));
			}
			W.list.push(T);
		}
	}
	W.list.retain(|X| Seen.insert(X.clone()));
	W

}

const INTENTS: &[(&[&str], bool)] = &[
	(&["get", "rid", "of"], true),
	(&["turn", "off"], true),
	(&["turn", "on"], false),
	(&["switch", "off"], true),
	(&["switch", "on"], false),
	(&["disable"], true),
	(&["enable"], false),
	(&["stop"], true),
	(&["remove"], true),
	(&["hide"], true),
	(&["unhide"], false),
	(&["show"], false),
	(&["change"], false),
	(&["make"], false),
	(&["set"], false),
	(&["use"], false),
	(&["kapat"], true),
	(&["ac"], false),
	(&["gizle"], true),
	(&["goster"], false),
	(&["degistir"], false),
	(&["kaldir"], true),
	(&["durdur"], true),
];

const STOP: &[&str] = &[
	"a", "an", "the", "how", "do", "does", "did", "i", "im", "me", "my", "to", "is", "are", "was", "there", "any", "anyway", "way", "can",
	"could", "should", "would", "it", "its", "this", "that", "so", "on", "of", "in", "for", "from", "with", "and", "or", "but", "please",
	"want", "need", "have", "has", "get", "setting", "settings", "option", "options", "feature", "foldwick", "nasil", "ben", "bir",
	"var", "mi", "mu", "ayar", "ayari", "ayarlar", "acaba", "lutfen", "icin", "ile", "ve", "bu", "su",
];

#[derive(Debug, Clone, Default)]
struct Query {
	raw: String,
	content: Vec<String>,
	shown: Vec<String>,
	words: Vec<String>,
	intent_words: Vec<String>,
	offish: bool,
}

impl Query {
	fn typed(&self, I: usize) -> String {
		self.shown.get(I).or(self.content.get(I)).cloned().unwrap_or_default()
	}
}

pub(crate) fn is_searchable(Query: &str) -> bool {
	!parse(Query).content.is_empty() && Query.chars().filter(|C| C.is_alphanumeric() || *C == '^').count() >= 2
}

fn parse(Q: &str) -> Query {

	let At = tokens_at(Q);
	let Toks: Vec<String> = At.iter().map(|(_, W)| W.clone()).collect();
	let mut Out = Query { raw: Toks.join(" "), ..Default::default() };
	let mut I = 0;
	'next: while I < Toks.len() {
		for (Verb, Off) in INTENTS {
			if Toks.len() - I >= Verb.len() && Verb.iter().zip(&Toks[I..]).all(|(v, T)| v == T) {
				Out.words.push(Verb.join(" "));
				Out.intent_words.extend(Verb.iter().map(|v| v.to_string()));
				Out.offish |= Off;
				I += Verb.len();
				continue 'next;
			}
		}
		if Toks[I] == "fold" && Toks.get(I + 1).is_some_and(|n| n == "wick") {
			I += 2;
			continue;
		}
		if !STOP.contains(&Toks[I].as_str()) {
			let Typed = &Q[At[I].0.clone()];
			Out.shown.push(if Toks[I].ends_with('.') { Typed } else { Typed.trim_end_matches('.') }.to_string());
			Out.content.push(Toks[I].clone());
			Out.words.push(Toks[I].clone());
		}
		I += 1;
	}
	Out

}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
	Typo,
	Prefix,
	Exact,
}

fn typo_limit(W: &str) -> usize {
	match W.chars().count() {
		0..=4 => 0,
		5..=8 => 1,
		_ => 2,
	}
}

fn distance(A: &str, B: &str) -> usize {
	distance_within(A, B, usize::MAX)
}

fn distance_within(A: &str, B: &str, Limit: usize) -> usize {

	let (A, B): (Vec<char>, Vec<char>) = (A.chars().collect(), B.chars().collect());
	let W = B.len() + 1;
	let (mut Two, mut One, mut Row): (Vec<usize>, Vec<usize>, Vec<usize>) = (vec![0; W], (0..W).collect(), vec![0; W]);
	for I in 1..=A.len() {
		Row[0] = I;
		for J in 1..W {
			let Cost = usize::from(A[I - 1] != B[J - 1]);
			Row[J] = (One[J] + 1).min(Row[J - 1] + 1).min(One[J - 1] + Cost);
			if I > 1 && J > 1 && A[I - 1] == B[J - 2] && A[I - 2] == B[J - 1] {
				Row[J] = Row[J].min(Two[J - 2] + 1);
			}
		}
		if Row.iter().min().is_some_and(|&M| M > Limit) {
			return Limit.saturating_add(1);
		}
		std::mem::swap(&mut Two, &mut One);
		std::mem::swap(&mut One, &mut Row);
	}
	One[B.len()]

}

fn kind(W: &str, X: &str) -> Option<Kind> {

	if W == X {
		return Some(Kind::Exact);
	}
	if W.chars().count() >= 2 && X.starts_with(W) {
		return Some(Kind::Prefix);
	}
	let Limit = typo_limit(W);
	(Limit > 0 && W.chars().count().abs_diff(X.chars().count()) <= Limit && distance_within(W, X, Limit) <= Limit).then_some(Kind::Typo)

}

fn best_in(W: &str, Words: &Words) -> Option<Kind> {

	if Words.joined.contains(W) {
		return Some(Kind::Exact);
	}
	let mut Best = None;
	for X in &Words.list {
		match kind(W, X) {
			Some(Kind::Exact) => return Some(Kind::Exact),
			K => Best = Best.max(K),
		}
	}
	Best

}

fn bonus(K: Kind) -> i32 {
	match K {
		Kind::Exact => 20,
		Kind::Prefix => 10,
		Kind::Typo => -40,
	}
}

pub(crate) const WORDS: &[(&str, &str)] = &[
	("Güncelleme kanalı", "update channel stable canary nightly beta test builds prerelease güncelleme kanal beta test experimental updates test version new beta test sürümü"),
	("Pencere arka planı", "glass transparent see-through blur acrylic mica solid screenshot screen sharing cam şeffaf saydam bulanık ekran görüntüsü paylaşım hyperglass liquid glass transparency opacity not transparent opaque obs record recording screen share discord call stream capture black invisible snip kayıt yayın görünmüyor siyah стекло прозрачный размытие акрил слюда непрозрачный скриншот демонстрация экрана"),
	("Menü arka planı", "glass transparent blur right-click context menu cam şeffaf saydam sağ tık acrylic mica transparency стекло прозрачный размытие контекстное меню правая кнопка"),
	("Düz Dock (camsız)", "glass transparent see-through blur opaque taskbar screenshot screen sharing cam şeffaf saydam bulanık görev çubuğu ekran görüntüsü hyperglass transparency opacity not transparent obs record recording stream capture invisible black стекло прозрачный размытие непрозрачный панель задач скриншот демонстрация экрана убрать прозрачность"),
	("Simge büyütme", "zoom magnify hover grow bigger animation icons taskbar yakınlaştır büyüt büyüme hover animasyon simge görev çubuğu growing enlarge expand pop up fixed size same size no animation keep it small sabit boyut küçük kalsın увеличение значков значки иконки растут при наведении ховер анимация док панель задач"),
	("Pencere büyütülünce Dock küçülsün", "zoom grow hover bigger smaller shrink taskbar animation maximized büyüme küçülme görev çubuğu animasyon growing fixed size same size keep it small док растет уменьшается тонкий развернутое окно на весь экран"),
	("Windows görev çubuğu hiç kayarak çıkmasın", "taskbar slides pops up auto-hide autohide windows taskbar shows görev çubuğu otomatik gizle çıkıyor beliriyor disappear kayboluyor панель задач всплывает показывается автоскрытие скрыть совсем"),
	("Dock'u otomatik gizle", "taskbar auto-hide autohide hide görev çubuğu otomatik gizle sakla auto hide disappear hide when maximized kayboluyor док автоскрытие скрывать панель задач прячется"),
	("Dock boyutu", "size bigger smaller icons tray scale boyut büyük küçük simge tepsi размер дока больше меньше значки масштаб панель задач"),
	("Tepsi simgeleri sık dursun", "tray icons spacing system tray notification area tepsi simge aralık bildirim alanı трей значки тесно область уведомлений системный трей расстояние"),
	("Görev Yöneticisi olarak açılacak program", "task manager taskmgr process explorer görev yöneticisi"),
	("Windows Görev Yöneticisi yerine HyperTask'ı aç", "task manager taskmgr ctrl shift esc görev yöneticisi диспетчер задач процессы"),
	("Ctrl+Shift+Esc HyperTask'i açsın", "task manager taskmgr ctrl shift esc shortcut keyboard görev yöneticisi kısayol tuş диспетчер задач горячие клавиши сочетание"),
	("Klasör boyutlarını hesapla", "folder size sizes size column klasör boyutu boyut sütunu размер папок сколько весит папка столбец размер"),
	("Küçük resimleri göster", "thumbnails previews pictures images önizleme resim görsel миниатюры превью картинки изображения фото эскизы"),
	("Boşluk şunu açsın", "space spacebar preview quick look quicklook seer boşluk tuşu önizleme пробел предпросмотр быстрый просмотр"),
	("Tüm komutları göster", "right-click context menu missing commands shift create shortcut sağ tık eksik komut kısayol oluştur old context menu show more options long menu git bash here eski sağ tık контекстное меню правая кнопка нет пунктов отсутствуют команды создать ярлык"),
	("Animasyonlar", "animation motion effects reduce animasyon hareket efekt disable animations reduce motion performance mode low-end turn off effects animasyonları kapat анимации движение эффекты отключить уменьшить"),
	("Hızlı dosya işlemleri", "copy move speed slow stuck engine kopyala taşı hız yavaş takılıyor motor копирование перемещение скорость медленно зависло движок"),
	("Başka programlardan açılan klasörler şurada açılsın", "new tab new window separate windows open folder tabs explorer win+e double click desktop yeni sekme yeni pencere ayrı pencere klasör aç sekmeler masaüstü disable tabs no tabs virtual desktop open in new window sekmesiz новая вкладка новое окно отдельные окна папка открывается браузер рабочий стол двойной щелчок"),
	("Klasörler, Win+E ve Dosya Gezgini foldwick'te açılsın", "default file explorer win+e replace explorer open folders varsayılan dosya gezgini explorer yerine default explorer instead of explorer hijack file explorer opens win+r disable file explorer explorer.exe varsayılan dosya yöneticisi файловый менеджер по умолчанию проводник заменить"),
	("Explorer pencereleri foldwick'e taşınsın", "file explorer windows replace explorer catch dosya gezgini explorer yerine open folders file explorer opens проводник окна папок перехватывать заменить"),
	("Windows kabuğu olarak foldwick (deneysel)", "shell explorer.exe replace explorer desktop taskbar start menu kabuk masaüstü görev çubuğu başlat оболочка заменить проводник рабочий стол панель задач пуск"),
	("Pencere kapatılınca arka planda çalışmaya devam et", "background tray fast start win+e speed arka plan tepsi hızlı açılış фон трей быстрый запуск скорость закрыл окно работает"),
	("Windows başladığında foldwick'i aç", "startup autostart boot sign in başlangıç otomatik başlat açılış автозапуск загрузка вход в систему старт"),
	("Oturum açıldığında foldwick'i aç", "startup autostart boot sign in login başlangıç otomatik başlat açılış"),
	("Güncellemeden sonra yenilikleri göster", "whats new changelog release notes update tab page yenilikler sürüm notları güncelleme sekme"),
	("Masaüstüne kar yağsın", "snow falling desktop wallpaper new year christmas winter flakes kar masaüstü yılbaşı снег рабочий стол новый год снежинки"),
	("Kar tanesi sayısı", "snow flakes amount density many thick kar yoğunluk снег снежинки количество густота плотность"),
	("Kar tanesi boyutu", "snow flake size big small kar büyüklük снег размер снежинок крупные мелкие"),
	("Düşme hızı", "snow falling speed fast slow kar hız снег скорость падения быстро медленно"),
	("Yana salınım", "snow sway wind sideways drift kar rüzgar снег ветер качание вбок"),
	("Ses simgesine sağ tık menüyü açsın", "sound volume right click menu output devices speakers mixer ses sağ tık menü çıkış aygıtı hoparlör karıştırıcı звук громкость правая кнопка меню устройства вывода динамики микшер"),
	("Yeniden başlat ve kapat sormadan çalışsın", "shutdown power confirm confirmation restart yeniden başlat kapat onay выключение перезагрузка подтверждение спрашивает питание"),
	("Cam, arkasındakine uysun", "glass transparent transparency blur cam şeffaf"),
	("Dock saydamlığı", "glass transparent transparency see-through opacity cam şeffaf saydam"),
	("İşaretçi üzerindeyken küçük kalsın", "grow growing bigger zoom hover keep it small büyüme küçük kalsın"),
	("Daralsın da", "grow growing bigger zoom shrink keep it small büyüme küçük kalsın"),
	("Orta ada yan adalar kadar alçak olsun", "grow growing bigger zoom low keep it small büyüme küçük kalsın"),
	("Güncellemeleri kendiliğinden denetle ve indir", "never check stop update notifications updates güncelleme denetleme"),
	("HyperIsland: ses, medya ve aygıtlar için açılan ada (deneysel)", "media pop up popup dynamic island notch music island now playing pill island volume popup osd medya ada ses penceresi"),
	("foldwick nasıl çalışsın", "default file manager default explorer replace explorer instead of explorer hijack win+e win+r open folders use explorer again disable file explorer give explorer back explorer.exe varsayılan dosya yöneticisi dosya gezgini explorer yerine gezgini geri getir"),
	("Dock için ekranda yer ayır", "windows under the dock reserve room space maximized one bar"),
	("Dock tarzı", "one bar merged fused unify islands single bar solid taskbar like windows taskbar everything together tek çubuk birleşik"),
	("Görev çubuğu düzeni", "center centre centered middle windows 11 style like win11 start in the middle search in the middle align ortala ortada windows 11 gibi apps left like windows 10 taskbar layout"),
	("foldwick Başlat menüsünü kullan", "start11 open-shell startallback other start menu windows start menu windows key win key lmeta two start menus başlat menüsü windows tuşu iki başlat"),
	("Tüm tepsi simgeleri adada (^ paneli olmadan)", "tray system tray notification area hidden icons overflow ^ chevron pin tray icon eartrumpet show all tray icons tepsi bildirim alanı gizli simgeler"),
	("Tepsi iki satırda", "tray system tray notification area tepsi трей два ряда значки область уведомлений"),
	("foldwick Dock'unu kullan", "tray system tray taskbar görev çubuğu tepsi"),
	("Alt+Tab foldwick'in pencere değiştiricisini açsın", "alt tab alt+tab switcher task switcher window switcher win+tab panels so small windows' own alt+tab pencere değiştirici"),
	("Windows tuşu foldwick Başlat'ını açsın", "start11 open-shell startallback other start menu windows start menu windows key win key lmeta two start menus win+d win+r başlat menüsü windows tuşu iki başlat"),
	("Programların tepsi simgeleri Dock'ta", "tray system tray notification area hidden icons tray icons tepsi bildirim alanı gizli simgeler"),
	("Dock çalışırken Windows görev çubuğunu gizle", "taskbar windows taskbar shows two bars hide taskbar görev çubuğu görev çubuğunu gizle"),
	("Ses ve medya tuşları foldwick'in açılır penceresini göstersin", "volume keys media keys volume pop up osd ses tuşları medya tuşları"),
	("Hareketli duvar kâğıtlarıyla çalış (Wallpaper Engine, Lively)", "wallpaper engine lively live wallpaper animated wallpaper interactive wallpaper gif wallpaper rainmeter duplicate icons double icons black desktop fences stardock hareketli duvar kâğıdı çift simge siyah masaüstü"),
	("foldwick masaüstü (duvar kâğıdı ve simgeler)", "duplicate icons double icons black desktop fences çift simge siyah masaüstü"),
	("Her zaman klasik Windows menüsü", "old context menu classic menu win11 menu windows 10 menu show more options nanazip eski sağ tık klasik menü"),
	("Yılbaşı süsleri", "christmas xmas snow dust decorations festive holiday sparkles christmas dock frost yılbaşı kar süs buz"),
	("DirectLook: Boşlukla önizleme", "space spacebar quick look quicklook preview peek seer boşluk tuşu önizleme"),
	("Ayarları dışa aktar", "export import backup back up sync settings new pc laptop transfer settings settings.toml copy my setup yedekle dışa aktar içe aktar"),
	("Ayarları içe aktar", "import backup restore new pc laptop transfer settings settings.toml copy my setup yedekle içe aktar"),
	("Tüm ayarları varsayılanlara döndür", "reset factory defaults start over restore sıfırla"),
	("Sürücü alanı sayıyla", "free space disk space storage left remaining space total space how full boş alan disk alanı"),
	("Boş alanı göster", "free space disk space remaining space boş alan"),
	("Klasör ağacı", "drives missing drives section this pc tree view collapsible folders chevrons storage sürücüler yok"),
	("Dock'u her ekranda göster", "second monitor other screen one monitor only multi monitor multiple displays every screen ikinci ekran çoklu monitör"),
	("Listeden açılan klasörler yeni sekmede açılsın", "new tab new window open in new window yeni sekme"),
	("Her klasörde aynı düzen ve sıralama", "column order same columns everywhere global columns every folder same view make default for all folders column width her klasör aynı sütun sırası"),
	("Windows'un adlarda izin vermediği karakterleri düzelt", "dot at the end trailing dot trailing space dot disappears spaces before extension sondaki nokta"),
	("Arşivleri klasör gibi aç", "winrar 7-zip open zip in archive program zip opens inside arşiv programı"),
	("Ad çakışmasını pencerenin ortasında sor", "overwrite replace skip keep both prompt popup dialog conflict already exists same name üzerine yaz değiştir atla aynı ad"),
	("İlerleme nerede görünsün", "status center copy progress progress popup too small progress window kopyalama ilerlemesi"),
	("Önizlemede orta tıkla pencereyi kapat", "middle click wheel click close window mouse wheel close orta tık"),
	("Masaüstünü göster şeridi", "show desktop win+d peek aero peek desktop button masaüstünü göster"),
	("Küçültülen pencereler Dock'a doğru uçsun", "minimize animation genie fly minimise effect küçültme animasyonu"),
	("Saatte saniyeleri göster", "clock time seconds 12-hour 24-hour saat saniye"),
	("Saatin altında tarih", "clock time date hide date hide clock saat tarih"),
	("Win+V ile foldwick pano geçmişini aç", "clipboard win+v paste history pano geçmişi"),
	("Win+. ile foldwick emoji panelini aç", "emoji win+. win+; kaomoji"),
	("Hızlıyken gerçek imleci gizle", "pointer disappears cursor gone trail mouse blur imleç kayboluyor"),
	("Windows'un kendi uygulamaları klasörü değil, yalnızca dosyayı açsın", "trusted source unblock photos warning photos previous next güvenilir kaynak"),
	("Klasörde yazınca", "type to search live filter find as you type quick find yazarak arama"),
	("Ayarlar ve Geri Dönüşüm Kutusu yeni sekmede açılsın", "settings in new tab keep my folder tab ayarlar yeni sekmede"),
	("Çizim", "high cpu gpu slow lag performance yüksek cpu yavaş"),
	("Total Commander tuşları", "total commander f5 copy f6 move orthodox"),
	("Kartı fare seçsin", "alt tab alt+tab switcher task switcher window switcher pencere değiştirici"),
	("Değiştiricinin arkasında cam", "alt tab alt+tab switcher task switcher window switcher pencere değiştirici glass transparent cam стекло прозрачный жидкое стекло убрать прозрачность сплошной фон переключатель окон"),
	("Öğeleri tek tıklamayla aç", "один клик двойной щелчок открывать папки одним кликом нажатием сразу главная быстрый доступ плитки"),
	("Dosya uzantılarını göster", "расширения файлов показывать скрывать тип файла"),
	("Önizleme paneli", "предпросмотр панель справа превью"),
	("Tema", "тема оформление цвета темная светлая"),
	("Yazı tipi", "шрифт размер текста"),
	("Akıcı kaydırma", "плавная прокрутка скролл мышь колесо"),
	("Kaydırma çubuğu hep görünsün", "полоса прокрутки скроллбар всегда показывать"),
	("Simge boyutu", "размер значков иконок крупные мелкие"),
];

const OLD_NAMES: &[(&str, &[&str])] = &[
	("Güncelleme kanalı", &["Take beta versions too"]),
	("Programların tepsi simgeleri Dock'ta", &["Let foldwick collect tray icons too"]),
	("Alt+Tab foldwick'in pencere değiştiricisini açsın", &["Alt+Tab opens foldwick's window switcher (experimental)"]),
	("Explorer pencereleri foldwick'e taşınsın", &["Catch Explorer windows", "Explorer windows other programs open", "Folder windows opened in File Explorer", "Explorer'da açılan klasör pencereleri"]),
	("Klasörler, Win+E ve Dosya Gezgini foldwick'te açılsın", &["Make foldwick the default file manager", "Default file manager (experimental)", "Folders and Win+E open in foldwick", "Set as default file manager", "Varsayılan dosya yöneticisi olarak ayarla"]),
	("Win+V ile foldwick pano geçmişini aç", &["Own clipboard history (experimental)"]),
	("foldwick masaüstü (duvar kâğıdı ve simgeler)", &["Use Windows' own desktop", "Windows'un kendi masaüstünü kullan"]),
	("Hareketli duvar kâğıtlarıyla çalış (Wallpaper Engine, Lively)", &["Live wallpaper apps", "Canlı duvar kâğıdı uygulamaları"]),
	("Düz Dock (camsız)", &["Solid background", "Düz arka plan"]),
	("Pencere arka planı", &["Background material", "Arka plan malzemesi"]),
	("Menü arka planı", &["Popup menu material", "Açılır menü malzemesi"]),
	("Pencere büyütülünce Dock küçülsün", &["Make the dock thin when a window is maximized", "Pencere büyütüldüğünde dock'u incelt"]),
	("Dock için ekranda yer ayır", &["Keep windows from going under the dock", "Pencereler dock'un altına girmesin"]),
	("Windows görev çubuğu hiç kayarak çıkmasın", &["Keep the Windows taskbar fully hidden", "Windows görev çubuğu tamamen gizli kalsın"]),
	("Görev çubuğu düzeni", &["Apps on the left", "Start and search in the middle", "Uygulamalar solda", "Başlat ve arama ortada"]),
	("Simge üzerinde kaydırmak şunu değiştirsin", &["Scroll over an icon to change the app's volume", "Scroll over an icon to change the overall volume", "Simge üzerinde kaydırarak uygulamanın sesini ayarla", "Simge üzerinde kaydırarak sistemin sesini ayarla"]),
	("Dock'un yeri", &["Dock on the right edge", "Dock sağ kenarda"]),
	("Tepsi simgeleri sık dursun", &["Compact tray", "Sıkışık tepsi"]),
	("Başka programlardan açılan klasörler şurada açılsın", &["Folders opened from elsewhere", "Başka yerden açılan klasörler"]),
	("Windows'un adlarda izin vermediği karakterleri düzelt", &["Correct characters names cannot have", "Adlardaki geçersiz karakterleri düzelt"]),
	("Çizim", &["Rendering mode", "Çizim yöntemi"]),
	("DirectLook: Boşlukla önizleme", &["Use DirectLook", "DirectLook'u kullan"]),
	("Boşluk şunu açsın", &["Space opens QuickLook", "Space opens Seer", "Boşluk QuickLook'u açsın", "Boşluk Seer'i açsın"]),
	("Dar kenar çubuğu (yalnızca simgeler)", &["Sidebar icon rail", "Kenar çubuğu simge şeridi"]),
	("Resmin belirginliği", &["Visibility", "Görünürlük"]),
	("Windows Dosya Gezgini gibi görünsün", &["Windows File Explorer look", "Windows Dosya Gezgini görünümü"]),
	("Dosya Gezgini'nin boyutları ve aralıkları", &["File Explorer's measures", "Dosya Gezgini'nin ölçüleri"]),
	("Windows'un simgeleri: kenar çubuğunda ve sekmelerde", &["Windows icons in the sidebar and on tabs", "Kenar çubuğunda ve sekmelerde Windows simgeleri"]),
	("Windows'un simgeleri: araç çubuğunda", &["Windows icons", "Windows simgeleri"]),
	("Windows'un simgeleri: menülerde", &["Windows icons in menus", "Menülerde Windows simgeleri"]),
	("Araç çubuğu Ana Sayfa'da da kalsın", &["Keep the command bar on Home", "Komut çubuğu Ana Sayfa'da da dursun"]),
	("Araç çubuğunun yüksekliği", &["Command bar height", "Komut çubuğunun yüksekliği"]),
	("Sürücü alanı sayıyla", &["Show drive space in numbers", "Sürücülerin doluluğunu sayıyla göster"]),
	("Cam, arkasındakine uysun", &["Glass follows what is behind it", "Cam, arkasındakine göre açılıp koyulaşsın"]),
	("Dock performans kipi", &["Performance mode", "Performans kipi"]),
	("Küçültülen pencereler Dock'a doğru uçsun", &["Minimized windows fly toward the taskbar", "Küçültülen pencereler görev çubuğuna doğru uçsun"]),
	("Tek çubuğun görünüşü", &["Dock backdrop when maximized", "Büyütülmüş pencerede dock arka planı"]),
	("Pencere büyükken çubuk düz olsun", &["The bar turns opaque for maximized windows", "Büyütülmüş pencerede çubuk opak olsun"]),
	("İşaretçi üzerindeyken küçük kalsın", &["Keep the dock thin under the pointer", "İşaretçi üzerindeyken ince kalsın"]),
	("Daralsın da", &["Compact thin Dock when a window is maximized", "Pencere büyütüldüğünde ince Dock'u daralt"]),
	("Yaylı animasyonlar", &["Lively animations", "Canlı animasyonlar"]),
	("Yazı rengi", &["The Dock's text color", "Dock'un yazı rengi"]),
	("Dock'ta arama", &["Search"]),
	("HyperIsland: ses, medya ve aygıtlar için açılan ada (deneysel)", &["HyperIsland (experimental)", "HyperIsland (deneysel)"]),
	("HyperIsland'da Caps Lock ve Num Lock", &["Lock keys in HyperIsland", "HyperIsland'da kilit tuşları"]),
	("Dock'ta Görev Yöneticisi", &["Show Task Manager in the Dock", "Görev Yöneticisi'ni dock'ta göster"]),
	("Tüm tepsi simgeleri adada (^ paneli olmadan)", &["All tray icons on the island", "Tepsi simgelerinin tümü adada"]),
	("Saatin altında tarih", &["Leave the date out of the clock", "Saatin altında tarihi gösterme"]),
	("Klavye dili değişince göster", &["Show the language when it changes", "Dil değişince göster"]),
	("Kartı fare seçsin", &["Alt+Tab: the mouse chooses a card", "Alt+Tab'da fare kartı seçsin"]),
	("Değiştiricinin arkasında cam", &["Alt+Tab: glass background", "Alt+Tab'da cam arka plan"]),
	("Diğer programların simge rozetleri", &["Show other programs' icon overlays", "Diğer programların simge işaretlerini göster"]),
	("Korunan işletim sistemi dosyaları da", &["Show protected operating system files", "Korunan işletim sistemi dosyalarını göster"]),
	("Liste düzeninde de", &["Show thumbnails in the List layout too", "Liste düzeninde de küçük resim göster"]),
	("Yeni klasörlerin düzeni", &["Default layout", "Varsayılan düzen"]),
	("Satır boyutu (Ayrıntılar)", &["Default row size", "Varsayılan satır boyutu"]),
	("Simge boyutu (Izgara)", &["Default icon size", "Varsayılan simge boyutu"]),
	("Her klasörde aynı düzen ve sıralama", &["Use the same layout and sorting in all folders", "Düzen ve sıralamayı tüm klasörlerde eşitle"]),
	("Satırın boş yerinden sürükleyince seçim kutusu çizilsin", &["Start a selection box from a row's empty space", "Satırın boş yerinden seçim kutusu başlat"]),
	("Silmeden önce sor", &["Confirm before deleting", "Silmeden önce onay iste"]),
	("İlerleme nerede görünsün", &["Transfer progress", "Aktarım ilerlemesi"]),
	("Listeden açılan klasörler yeni sekmede açılsın", &["Open folders in a new tab", "Klasörleri yeni sekmede aç"]),
	("Bölmeler", &["Dual pane orientation", "Çift bölme yönü"]),
	("Sekme başlığında iki klasör", &["Dual pane: both panes' folders on the tab", "Çift bölmede sekmede iki bölmenin klasörü"]),
	("Sekmenin üzerine gelince öbür bölmenin klasörü", &["Other pane's folder when pointing at a dual-pane tab", "Çift bölmeli sekmenin üzerine gelince öbür bölmenin klasörü"]),
	("Tüm komutları göster", &["Always show every command in the right-click menu", "Sağ tık menüsünde her zaman tüm komutlar"]),
	("Çift tıklama resimleri DirectLook'ta açsın", &["Open pictures in DirectLook", "Resimleri DirectLook'ta aç"]),
	("Gösterilen dosya ve klasör sayısı", &["File and folder result limit", "Dosya ve klasör sonuç sınırı"]),
	("foldwick'in ad dizini (hızlı)", &["Fast search index", "Hızlı arama dizini"]),
	("Windows Arama dizini (dosya içerikleri, kind:, size:)", &["Use the Windows Search index", "Aramada Windows dizinini kullan"]),
	("Güncellemeleri kendiliğinden denetle ve indir", &["Download updates automatically", "Güncellemeleri kendiliğinden indir"]),
	("Kod düzenleyici (“Düzenleyicide aç”)", &["Editor", "Düzenleyici"]),
	("Tepsi simgesini gizle", &["Hide system tray icon"]),
	("Dock'ta süs olmasın", &["No decorations on the Dock"]),
	("Uygulamaların düğmelerine koyduğu rozetler", &["Show the badges apps put on their taskbar buttons"]),
];

const PHRASES: &[(&str, &[&str], &str)] = &[
	("Pencere arka planı", &["black in screenshot", "invisible in obs", "not in screen share", "friend can't see my dock", "can't record", "cam"], "HyperGlass ekran görüntülerine ve kayıtlara girmez: başka bir malzeme seçin, örneğin Düz."),
	("Düz Dock (camsız)", &["glass dock", "glass effect dock", "dock transparent"], "Düz Dock, Dock'un camını kapatır."),
	("Windows görev çubuğu hiç kayarak çıkmasın", &["taskbar slides up", "taskbar pops up", "windows taskbar shows over the dock", "görev çubuğu çıkıyor"], "Windows'un kendi görev çubuğunun yukarı kaymasını önler."),
	("Pencere büyütülünce Dock küçülsün", &["icons still grow", "dock grows with magnification off", "zero growth", "fixed size dock"], "Dock, bir pencere büyütülmüşken inceldiği boyuttan yeniden büyür."),
	("Simge büyütme", &["animations magnify", "animation dock", "no magnify"], "Animasyonlar ayarı yalnızca yumuşak geçişleri kaldırır; büyümeyi durdurmak için burada Kapalı'yı seçin."),
	("Dock için ekranda yer ayır", &["one bar does not work", "one bar not working", "islands come back"], "Tek çubuk için “Dock için ekranda yer ayır” açık olmalı; otomatik gizleme açık kalabilir."),
	("Klasörler, Win+E ve Dosya Gezgini foldwick'te açılsın", &["folders open in explorer", "explorer opens instead", "win+e opens this pc", "replace file explorer", "default manager", "default file manager", "disable file explorer"], "Klasörler ve Win+E foldwick'te açılır."),
	("foldwick nasıl çalışsın", &["i want file explorer back", "disable foldwick explorer", "use the default explorer", "explorer back"], "“Explorer'ın yanında” seçeneğini seçin."),
	("Windows başladığında foldwick'i aç", &["stop opening", "opens when windows starts", "starts with windows"], "“Windows başladığında foldwick'i aç” ayarını kapatın."),
	("Hareketli duvar kâğıtlarıyla çalış (Wallpaper Engine, Lively)", &["wallpaper engine not working", "duplicate desktop icons", "black desktop"], ""),
	("Windows tuşu foldwick Başlat'ını açsın", &["two start menus", "windows start menu opens"], ""),
	("Alt+Tab foldwick'in pencere değiştiricisini açsın", &["disable alt tab", "alt tab small", "turn off foldwick alt tab"], "Kapalıyken Windows'un kendi Alt+Tab'ı gelir; Dock çalışmaya devam eder."),
	("HyperIsland: ses, medya ve aygıtlar için açılan ada (deneysel)", &["media pop up", "volume pop up", "media popup"], ""),
	("Tüm tepsi simgeleri adada (^ paneli olmadan)", &["tray icons hidden", "icons in ^", "not hidden in the ^"], ""),
	("Güncelleme kanalı", &["stayed on the beta", "switching to stable"], "Kararlı'ya dönünce bir sonraki kararlı sürüm çıkana kadar bu sürüm kalır."),
	("Klasör ağacı", &["drives section missing"], "Klasör ağacı açıkken sürücüler ağacın içindedir."),
	("Düzenini değiştirdiğiniz klasörler kendi düzenini korur", &["columns come back", "folders first does nothing", "layout resets"], "Düzenini değiştirdiğiniz klasörler kendi düzenini korur."),
	("Hızlıyken gerçek imleci gizle", &["pointer disappears"], ""),
	("Windows'un kendi uygulamaları klasörü değil, yalnızca dosyayı açsın", &["photos asks trusted source"], ""),
	("Arşivleri klasör gibi aç", &["zip opens inside foldwick"], ""),
	("Tüm komutları göster", &["create shortcut missing"], "Seyrek kullanılan komutlar Shift+sağ tıkla gelir."),
	("Her zaman klasik Windows menüsü", &["win11 context menu", "windows 11 menu"], "Windows 11'in kendi menüsü sunulmaz: foldwick'in menüsü ya da klasik menü açılır."),
	("Çizim", &["high cpu"], ""),
	("Windows'un adlarda izin vermediği karakterleri düzelt", &["dot disappears at the end"], ""),
	("Dock'u otomatik gizle", &["auto hide"], ""),
	("Win+Shift+S diğer programlara kalsın", &["win shift s taken", "ctrl shift s taken"], "Win+Shift+S yalnızca foldwick Windows kabuğuyken onundur; bu anahtar onu başka programlara bırakır."),
	("Win+V diğer programlara kalsın", &["win v taken"], ""),
	("Win+V ile foldwick pano geçmişini aç", &["win+v"], ""),
	("Sürücü alanı sayıyla", &["free space"], ""),
	("Dock boyutu", &["dock bigger", "dock smaller"], ""),
	("Değiştiricinin arkasında cam", &["убрать стекло"], ""),
];

const POPULAR: &[&str] = &[
	"foldwick nasıl çalışsın",
	"Klasörler, Win+E ve Dosya Gezgini foldwick'te açılsın",
	"Pencere arka planı",
	"Düz Dock (camsız)",
	"Simge büyütme",
	"Pencere büyütülünce Dock küçülsün",
	"Güncelleme kanalı",
	"Dock'u otomatik gizle",
	"Windows görev çubuğu hiç kayarak çıkmasın",
	"Dock için ekranda yer ayır",
	"HyperIsland: ses, medya ve aygıtlar için açılan ada (deneysel)",
	"foldwick Dock'unu kullan",
	"Hareketli duvar kâğıtlarıyla çalış (Wallpaper Engine, Lively)",
	"Tüm komutları göster",
	"Tüm tepsi simgeleri adada (^ paneli olmadan)",
	"Görev çubuğu düzeni",
	"foldwick Başlat menüsünü kullan",
	"Başka programlardan açılan klasörler şurada açılsın",
	"DirectLook: Boşlukla önizleme",
	"Dock'u her ekranda göster",
	"Yılbaşı süsleri",
	"Ayarları dışa aktar",
	"Sürücü alanı sayıyla",
	"Klasör ağacı",
	"Windows başladığında foldwick'i aç",
	"Menü arka planı",
	"Dock boyutu",
	"Animasyonlar",
	"Explorer pencereleri foldwick'e taşınsın",
];

struct Known {
	key: HashMap<String, &'static str>,
	fields: HashMap<String, Vec<&'static str>>,
	switches: HashSet<String>,
}

impl Known {
	fn new() -> Self {

		let t = crate::i18n::t;
		let mut Key = HashMap::new();
		let Titles = WORDS.iter().map(|W| W.0).chain(OLD_NAMES.iter().map(|O| O.0)).chain(PHRASES.iter().map(|P| P.0)).chain(POPULAR.iter().copied());
		for K in Titles {
			Key.insert(K.to_string(), K);
			Key.insert(t(K).to_string(), K);
		}
		let mut Fields: HashMap<String, Vec<&'static str>> = HashMap::new();
		let mut Switches = HashSet::new();
		for &(Field, Title, shown) in LABELS {
			Fields.entry(t(Title).to_string()).or_default().push(Field);
			if matches!(shown, Shown::Switch | Shown::Flipped) {
				Switches.insert(t(Title).to_string());
			}
		}
		for E in crate::dock_page::entries() {
			Fields.entry(E.title.to_string()).or_default().push(E.field);
			if matches!(E.control, crate::dock_page::Control::Switch(..) | crate::dock_page::Control::Magnify(..)) {
				Switches.insert(E.title.to_string());
			}
		}
		for E in crate::desktop_page::entries() {
			Fields.entry(E.title.to_string()).or_default().push(E.field);
			if matches!(E.control, crate::desktop_page::Control::Switch(..)) {
				Switches.insert(E.title.to_string());
			}
		}
		Known { key: Key, fields: Fields, switches: Switches }

	}
}

struct Indexed {
	title_ui: Words,
	title_en: Words,
	raw_ui: String,
	raw_en: String,
	syn: Words,
	old: Vec<(&'static str, Words)>,
	fields: Vec<&'static str>,
	desc: Words,
	page: Words,
	phrases: Vec<(Vec<String>, &'static str)>,
	switch: bool,
	popular: i32,
}

fn index(D: &Doc, Known: &Known) -> Indexed {

	let Key = Known.key.get(&D.title).copied();
	let En = crate::i18n::english_of(&D.title).unwrap_or("");
	let DescEn = crate::i18n::english_of(&D.desc).unwrap_or("");
	let Fields = Known.fields.get(&D.title).cloned().unwrap_or_default();
	let SynText: Vec<&str> = Key.into_iter().flat_map(|K| WORDS.iter().filter(move |W| W.0 == K).map(|W| W.1)).collect();
	let (TitleF, EnF) = (fold(&D.title), fold(En));
	let Old = Key
		.into_iter()
		.flat_map(|K| OLD_NAMES.iter().filter(move |O| O.0 == K).flat_map(|O| O.1.iter().copied()))
		.filter(|O| fold(O) != TitleF && fold(O) != EnF)
		.map(|O| (O, words_of(&[O])))
		.collect();
	let Phrases = Key
		.into_iter()
		.flat_map(|K| PHRASES.iter().filter(move |P| P.0 == K))
		.flat_map(|(_, List, Sentence)| List.iter().map(move |Ph| (parse(Ph).words, *Sentence)))
		.filter(|(W, _)| !W.is_empty())
		.collect();
	Indexed {
		title_ui: words_of(&[&D.title]),
		title_en: words_of(&[En]),
		raw_ui: tokens(&D.title).join(" "),
		raw_en: tokens(En).join(" "),
		syn: words_of(&SynText),
		old: Old,
		fields: Fields,
		desc: words_of(&[&D.desc, DescEn]),
		page: words_of(&[&D.page]),
		phrases: Phrases,
		switch: Known.switches.contains(&D.title),
		popular: Key.and_then(|K| POPULAR.iter().position(|P| *P == K)).map_or(0, |I| 30 - I as i32),
	}

}

fn in_query(P: &str, Q: &Query) -> bool {
	Q.words.iter().any(|W| W == P || (P.chars().count() >= 4 && W.starts_with(P)))
}

fn score(Ix: &Indexed, Q: &Query) -> Option<(Tier, i32, Why, bool)> {

	let mut Best: Option<(Tier, i32, Why, bool)> = None;
	let mut Take = |C: (Tier, i32, Why, bool)| {
		if Best.as_ref().is_none_or(|B| (C.0, C.1) > (B.0, B.1)) {
			Best = Some(C);
		}
	};
	if Q.raw == Ix.raw_ui || (!Ix.raw_en.is_empty() && Q.raw == Ix.raw_en) {
		Take((Tier::Exact, 0, Why::Own, false));
	}
	if Q.content.first().is_some_and(|W| Ix.fields.contains(&W.as_str()) && (W.contains('_') || Q.content.len() == 1)) {
		Take((Tier::Exact, 0, Why::Word(Q.typed(0)), false));
	}
	for (Words, Sentence) in &Ix.phrases {
		if Words.iter().all(|P| in_query(P, Q)) {
			Take((Tier::Problem, 20 * Words.len() as i32, Why::Problem(Sentence), false));
		}
	}
	let mut AllUi = true;
	let (mut Title, mut Words, mut Anywhere, mut Paged) = (Some(0), Some(0), Some(0), true);
	let mut Why = Why::Own;
	let mut Matched = 0;
	for (I, W) in Q.content.iter().enumerate() {
		let Ui = best_in(W, &Ix.title_ui);
		AllUi &= Ui.is_some();
		let T = Ui.max(best_in(W, &Ix.title_en));
		let Syn = best_in(W, &Ix.syn);
		let Old = Ix.old.iter().filter_map(|(Name, Ws)| best_in(W, Ws).map(|K| (K, *Name))).max_by_key(|X| X.0);
		let Own = T.max(Syn).max(Old.map(|O| O.0));
		let Desc = Own.max(best_in(W, &Ix.desc));
		let Page = Desc.max(best_in(W, &Ix.page));
		if T.is_none() && Own.is_some() && Why == Why::Own {
			Why = if Syn.is_some() { Why::Word(Q.typed(I)) } else { Why::OldName(Old.map_or("", |O| O.1)) };
		}
		Title = Title.zip(T).map(|(s, K)| s + bonus(K));
		Words = Words.zip(Own).map(|(s, K)| s + bonus(K));
		Anywhere = Anywhere.zip(Desc).map(|(s, K)| s + bonus(K));
		Paged &= Page.is_some();
		Matched += usize::from(Page.is_some());
	}
	let Cap = |s: i32| s.min(90);
	let InTitle = Q.intent_words.iter().filter(|v| Ix.title_ui.list.contains(v) || Ix.title_en.list.contains(v)).count() as i32 * 20;
	if let Some(s) = Title {
		Take((Tier::Title, Cap(s + InTitle) + if AllUi { 10 } else { 0 }, Why::Own, false));
	} else if let Some(s) = Words {
		Take((Tier::Words, Cap(s), Why, false));
	} else if let Some(s) = Anywhere {
		Take((Tier::Anywhere, Cap(s), Why::Own, false));
	} else if Paged {
		Take((Tier::Anywhere, -30, Why::Own, true));
	} else if Q.content.len() >= 3 && Matched + 1 >= Q.content.len() {
		Take((Tier::Partly, 0, Why::Own, false));
	}
	Best.map(|(Tier, Inner, Why, ByPage)| (Tier, Inner + if Q.offish && Ix.switch { 50 } else { 0 }, Why, ByPage))

}

fn scored(Ix: &[Indexed], Q: &Query) -> Vec<Hit> {
	Ix.iter().enumerate().filter_map(|(Index, X)| score(X, Q).map(|(Tier, Inner, Why, ByPage)| Hit { index: Index, tier: Tier, why: Why, inner: Inner, popular: X.popular, by_page: ByPage })).collect()
}

pub(crate) struct Index {
	ix: Vec<Indexed>,
	lens: Vec<usize>,
}

impl Index {
	pub(crate) fn new(Docs: &[Doc]) -> Self {

		let Known = Known::new();
		Index { ix: Docs.iter().map(|D| index(D, &Known)).collect(), lens: Docs.iter().map(|D| D.title.chars().count()).collect() }

	}

	pub(crate) fn search(&self, Query: &str) -> Vec<Hit> {

		if !is_searchable(Query) {
			return Vec::new();
		}
		let Q = parse(Query);
		let mut Hits = scored(&self.ix, &Q);
		if Q.content.len() >= 2 && Hits.iter().all(|H| H.tier <= Tier::Anywhere) {
			let Joined = Query { content: vec![Q.content.concat()], shown: vec![Q.shown.join(" ")], ..Q.clone() };
			for mut H in scored(&self.ix, &Joined) {
				H.inner -= 40;
				match Hits.iter_mut().find(|X| X.index == H.index) {
					Some(X) if (H.tier, H.inner) > (X.tier, X.inner) => *X = H,
					Some(_) => {}
					None => Hits.push(H),
				}
			}
		}
		Hits.sort_by(|A, B| {
			let Len = |H: &Hit| if H.by_page { 0 } else { self.lens[H.index] };
			(B.tier, B.inner, B.popular).cmp(&(A.tier, A.inner, A.popular)).then(Len(A).cmp(&Len(B))).then(A.index.cmp(&B.index))
		});
		Hits

	}
}

#[cfg(test)]
pub(crate) fn search(Docs: &[Doc], Query: &str) -> Vec<Hit> {
	Index::new(Docs).search(Query)
}

pub(crate) fn marks(Text: &str, Query: &str) -> Vec<Range<usize>> {

	let Q = parse(Query);
	pieces(Text)
		.into_iter()
		.filter(|(_, W)| {
			let Parts: Vec<&str> = std::iter::once(W.as_str()).chain(W.split(['+', '-', '_', '.'])).collect();
			Q.content.iter().any(|C| Parts.iter().any(|P| kind(C, P).is_some()))
		})
		.map(|(R, _)| R)
		.collect()

}

pub(crate) fn nearest(Docs: &[Doc], Query: &str, n: usize) -> Vec<usize> {

	let Q = parse(Query);
	if Q.content.is_empty() {
		return Vec::new();
	}
	let mut Seen = HashSet::new();
	let mut Near: Vec<(usize, usize, usize)> = Docs
		.iter()
		.enumerate()
		.filter_map(|(I, D)| {
			let Words = tokens(&D.title);
			let Cost: usize = Q.content.iter().map(|W| Words.iter().map(|X| distance(W, X)).min().unwrap_or(usize::MAX).min(W.chars().count())).sum();
			(Cost <= 2 * Q.content.len() && Cost < Q.content.iter().map(|W| W.chars().count()).sum::<usize>()).then_some((Cost, D.title.chars().count(), I))
		})
		.collect();
	Near.sort();
	Near.into_iter().filter(|X| Seen.insert(Docs[X.2].title.clone())).take(n).map(|X| X.2).collect()

}

pub(crate) const GROUP_ROWS: usize = 5;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Group<K> {
	pub key: K,
	pub rows: Vec<usize>,
	pub more: usize,
	pub first_hidden: Option<usize>,
	pub partly: bool,
}

pub(crate) fn groups<K: PartialEq + Copy>(Found: &[(K, bool)]) -> Vec<Group<K>> {

	let mut Out: Vec<Group<K>> = Vec::new();
	for Partly in [false, true] {
		let From = Out.len();
		for (I, &(Key, P)) in Found.iter().enumerate().filter(|X| X.1.1 == Partly) {
			match Out[From..].iter_mut().find(|G| G.key == Key) {
				Some(G) if G.rows.len() < GROUP_ROWS => G.rows.push(I),
				Some(G) => {
					G.more += 1;
					G.first_hidden.get_or_insert(I);
				}
				None => Out.push(Group { key: Key, rows: vec![I], more: 0, first_hidden: None, partly: P }),
			}
		}
	}
	Out

}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::i18n::{Lang, t};
	use crate::settings_nav::Sub;

	#[test]
	fn a_query_is_read_as_people_write_it() {

		assert_eq!(tokens("How to disable media pop up?"), ["how", "to", "disable", "media", "pop", "up"]);
		assert_eq!(tokens("win + r, Alt+Tab; dock_autohide"), ["win+r", "alt+tab", "dock_autohide"]);
		assert_eq!(tokens("ctrl + shift + esc"), ["ctrl+shift+esc"]);
		assert_eq!(tokens("not hidden in the ^"), ["not", "hidden", "in", "the", "^"]);
		assert_eq!(tokens("how do i stop it from opening."), ["how", "do", "i", "stop", "it", "from", "opening"]);
		assert_eq!(tokens("Win+. ile emoji"), ["win+.", "ile", "emoji"]);
		assert_eq!(tokens("Dock'u otomatik gizle"), ["docku", "otomatik", "gizle"]);
		assert_eq!(tokens("GÖREV ÇUBUĞU ÇIKIYOR"), ["gorev", "cubugu", "cikiyor"]);
		let Q = parse("Are there any way to disable alt tab from fold wick? i want to keep the dock");
		assert_eq!(Q.content, ["alt", "tab", "keep", "dock"]);
		assert!(Q.offish && Q.words.contains(&"disable".to_string()));
		let Q = parse("so how do i turn off this damn glass effect on the dock");
		assert_eq!(Q.content, ["damn", "glass", "effect", "dock"]);
		assert!(Q.words.contains(&"turn off".to_string()));
		assert!(parse("how do i").content.is_empty());
		assert!(parse("show me how to turn on").content.is_empty());

	}

	#[test]
	fn a_typo_is_forgiven_in_long_words_only() {

		assert_eq!(kind("dock", "lock"), None, "a four-letter word has no typo");
		assert_eq!(kind("thumbnials", "thumbnails"), Some(Kind::Typo));
		assert_eq!(kind("explroer", "explorer"), Some(Kind::Typo));
		assert_eq!(kind("magnifcation", "magnification"), Some(Kind::Typo));
		assert_eq!(kind("autohdie", "autohide"), Some(Kind::Typo));
		assert_eq!(kind("dock", "docku"), Some(Kind::Prefix));
		assert_eq!(kind("d", "dock"), None, "a one-letter word is no start of one");
		assert_eq!(distance("transparancy", "transparency"), 1);

	}

	const DRAWN_WITH_CX: &[(&str, Sub)] = &[
		("Pencere arka planı", Sub::AppearanceGlass),
		("Cam", Sub::AppearanceGlass),
		("Her zaman klasik Windows menüsü", Sub::ContextMenu),
		("Masaüstüne kar yağsın", Sub::GeneralSeasonal),
		("foldwick nasıl çalışsın", Sub::WindowsExplorer),
		("Windows başladığında foldwick'i aç", Sub::WindowsStartup),
		("Oturum açıldığında foldwick'i aç", Sub::WindowsStartup),
		("Ayarları dışa aktar", Sub::GeneralBackup),
		("Ayarları içe aktar", Sub::GeneralBackup),
		("Tüm ayarları varsayılanlara döndür", Sub::GeneralBackup),
		("Klasörler, Win+E ve Dosya Gezgini foldwick'te açılsın", Sub::WindowsExplorer),
		("Windows kabuğu olarak foldwick (deneysel)", Sub::WindowsExplorer),
		("Boşluk şunu açsın", Sub::LookWindow),
		("Güncelleme kanalı", Sub::Updates),
		("Düzenini değiştirdiğiniz klasörler kendi düzenini korur", Sub::FilesLayout),
	];

	const PAGES_SOURCE: &[&str] = &[include_str!("settings_view.rs")];

	#[test]
	fn the_words_point_at_real_settings() {

		let Has = |s: &str| crate::i18n_en::EN.iter().any(|(Tr, _)| *Tr == s);
		crate::i18n::set(Lang::Tr);
		let mut Real: HashSet<&str> = LABELS.iter().map(|L| L.1).collect();
		Real.extend(crate::dock_page::entries().iter().map(|E| E.title));
		Real.extend(crate::desktop_page::entries().iter().map(|E| E.title));
		for (Title, _) in DRAWN_WITH_CX {
			assert!(PAGES_SOURCE.iter().any(|src| src.contains(&format!("\"{Title}\""))), "no page draws {Title:?} any more");
			assert!(!Real.contains(Title), "{Title:?} is in LABELS or the entries: it needs no place in DRAWN_WITH_CX");
			Real.insert(*Title);
		}
		let Keys = WORDS.iter().map(|W| W.0).chain(OLD_NAMES.iter().map(|O| O.0)).chain(PHRASES.iter().map(|P| P.0)).chain(POPULAR.iter().copied());
		let mut Missing: Vec<&str> = Keys.filter(|K| !Real.contains(K)).collect();
		Missing.sort();
		Missing.dedup();
		assert!(Missing.is_empty(), "no setting is called so any more: {Missing:?}");
		for (_, List, Sentence) in PHRASES {
			assert!(Sentence.is_empty() || Has(Sentence), "{Sentence:?} has no English");
			for Ph in *List {
				assert!(!parse(Ph).words.is_empty(), "{Ph:?} is only little words");
			}
		}
		assert_eq!(POPULAR.len(), 29);
		assert_eq!(WORDS.iter().map(|W| W.0).collect::<HashSet<_>>().len(), WORDS.len(), "a title twice in the words");

	}

	fn sub_of(Field: &str) -> Sub {
		crate::settings_reset::sub_of_field(Field).unwrap_or(Sub::GeneralLanguage)
	}

	fn corpus() -> Vec<Doc> {

		let mut Out = Vec::new();
		let mut Seen = HashSet::new();
		let mut Add = |Title: &str, Desc: &str, sub: Sub| {
			if Seen.insert(Title.to_string()) {
				Out.push(Doc { title: Title.into(), desc: Desc.into(), page: crate::settings_view::page_words(sub) });
			}
		};
		for E in crate::dock_page::entries() {
			Add(E.title, E.desc.unwrap_or(""), E.section.sub());
		}
		for E in crate::desktop_page::entries() {
			Add(E.title, E.desc, Sub::Desktop);
		}
		for &(Field, Title, _) in LABELS {
			Add(t(Title), "", sub_of(Field));
		}
		for &(Title, sub) in DRAWN_WITH_CX {
			Add(t(Title), "", sub);
		}
		Out

	}

	fn first(Docs: &[Doc], Q: &str) -> Option<String> {
		search(Docs, Q).first().map(|H| Docs[H.index].title.clone())
	}

	fn in_lang(Lang: Lang, Body: impl Fn(&[Doc])) {

		crate::i18n::set(Lang);
		let Docs = corpus();
		Body(&Docs);
		crate::i18n::set(Lang::Tr);

	}

	#[test]
	fn the_golden_queries_give_their_setting_first() {

		let Golden: &[(&str, &str)] = &[
			("thumbnials", "Küçük resimleri göster"),
			("taskbar slides up", "Windows görev çubuğu hiç kayarak çıkmasın"),
			("media pop up", "HyperIsland: ses, medya ve aygıtlar için açılan ada (deneysel)"),
			("beta", "Güncelleme kanalı"),
			("obs", "Pencere arka planı"),
			("screenshot black", "Pencere arka planı"),
			("wallpaper engine", "Hareketli duvar kâğıtlarıyla çalış (Wallpaper Engine, Lively)"),
			("dock bigger", "Dock boyutu"),
			("center start", "Görev çubuğu düzeni"),
			("default file manager", "Klasörler, Win+E ve Dosya Gezgini foldwick'te açılsın"),
			("give explorer back", "foldwick nasıl çalışsın"),
			("take beta versions too", "Güncelleme kanalı"),
			("autohdie", "Dock'u otomatik gizle"),
			("zero growth", "Pencere büyütülünce Dock küçülsün"),
			("christmas", "Yılbaşı süsleri"),
			("free space", "Sürücü alanı sayıyla"),
			("win+v", "Win+V ile foldwick pano geçmişini aç"),
			("win v taken", "Win+V diğer programlara kalsın"),
			("win shift s taken", "Win+Shift+S diğer programlara kalsın"),
			("export", "Ayarları dışa aktar"),
			("high cpu", "Çizim"),
			("dock_autohide", "Dock'u otomatik gizle"),
			("magnifcation", "Simge büyütme"),
			("turn off hyperisland", "HyperIsland: ses, medya ve aygıtlar için açılan ada (deneysel)"),
		];
		for Lang in [Lang::En, Lang::Tr] {
			in_lang(Lang, |Docs| {
				for (Q, Want) in Golden {
					assert_eq!(first(Docs, Q).as_deref(), Some(t(Want)), "{Q:?} in {Lang:?}: {:?}", search(Docs, Q).iter().take(4).map(|H| &Docs[H.index].title).collect::<Vec<_>>());
				}
			});
		}
		in_lang(Lang::Tr, |Docs| {
			let Hit = search(Docs, "görünmüyor").into_iter().find(|H| Docs[H.index].title == "Pencere arka planı");
			assert_eq!(Hit.map(|H| H.why), Some(Why::Word("görünmüyor".into())));
			for (Q, Want) in [("cam", "Cam"), ("görev çubuğu çıkıyor", "Windows görev çubuğu hiç kayarak çıkmasın"), ("gorev cubugu cikiyor", "Windows görev çubuğu hiç kayarak çıkmasın")] {
				assert_eq!(first(Docs, Q).as_deref(), Some(Want), "{Q:?}");
			}
			for (Q, Want) in [("значки растут при наведении", "Simge büyütme"), ("открывать папки одним кликом", "Öğeleri tek tıklamayla aç"), ("убрать стекло", "Değiştiricinin arkasında cam"), ("значкм растут", "Simge büyütme")] {
				assert_eq!(first(Docs, Q).as_deref(), Some(Want), "{Q:?}: {:?}", search(Docs, Q).iter().take(4).map(|H| &Docs[H.index].title).collect::<Vec<_>>());
			}
		});
		in_lang(Lang::En, |Docs| {
			let Hits = search(Docs, "take beta versions too");
			assert_eq!(Hits[0].why, Why::OldName("Take beta versions too"));
			assert_eq!(search(Docs, "obs")[0].why, Why::Word("obs".into()));
			assert_eq!(search(Docs, "OBS")[0].why, Why::Word("OBS".into()));
			for (Q, Want) in [("transparancy", "Dock saydamlığı"), ("explroer", "Explorer pencereleri foldwick'e taşınsın")] {
				assert!(search(Docs, Q).iter().any(|H| Docs[H.index].title == t(Want)), "{Q:?}");
			}
			let Hits = search(Docs, "alt tab");
			let Top = &Docs[Hits[0].index];
			assert_eq!(Top.title, t("Alt+Tab foldwick'in pencere değiştiricisini açsın"));
			assert!(Hits.iter().take(5).any(|H| Docs[H.index].page.contains("Alt+Tab")), "no row of the Alt+Tab page");
		});

	}

	#[test]
	fn the_literal_faq_sentences_give_their_setting_first() {

		let Faq: &[(&str, &str)] = &[
			("How to disable media pop up?", "HyperIsland: ses, medya ve aygıtlar için açılan ada (deneysel)"),
			("So how do I turn off this damn glass effect on the dock", "Düz Dock (camsız)"),
			("Are there any way to disable alt tab from fold wick? i want to keep the dock", "Alt+Tab foldwick'in pencere değiştiricisini açsın"),
			("how can i make the tray icons show the the control center, not hidden in the ^", "Tüm tepsi simgeleri adada (^ paneli olmadan)"),
			("how can i disable animations entirely? so it doesnt go magnify the icons", "Simge büyütme"),
			("One bar setting does not work", "Dock için ekranda yer ayır"),
			("Wallpaper engine not working", "Hareketli duvar kâğıtlarıyla çalış (Wallpaper Engine, Lively)"),
			("I tried switching to Stable, but the app stayed on the beta after restart", "Güncelleme kanalı"),
			("HOW SHOULD MAKE RUSTFILES THE DEFAULT MANAGER AND DISABLE THE FILE EXPLORER", "Klasörler, Win+E ve Dosya Gezgini foldwick'te açılsın"),
			("is there a way to replace normal file explorer for this? like when using win + r", "Klasörler, Win+E ve Dosya Gezgini foldwick'te açılsın"),
			("how do i stop it from opening.", "Windows başladığında foldwick'i aç"),
			("does it have an auto hide feature", "Dock'u otomatik gizle"),
		];
		in_lang(Lang::En, |Docs| {
			for (Q, Want) in Faq {
				assert_eq!(first(Docs, Q).as_deref(), Some(t(Want)), "{Q:?}: {:?}", search(Docs, Q).iter().take(4).map(|h| &Docs[h.index].title).collect::<Vec<_>>());
			}
			assert!(matches!(search(Docs, "One bar setting does not work")[0].why, Why::Problem(s) if !s.is_empty()));
		});

	}

	#[test]
	fn every_setting_is_found_by_its_own_title() {
		for Lang in [Lang::En, Lang::Tr] {
			in_lang(Lang, |Docs| {
				for Q in ["how do i", "d", "", "  ", "the", "turn off"] {
					assert!(search(Docs, Q).is_empty(), "{Q:?} in {Lang:?}");
					assert!(!is_searchable(Q), "{Q:?}");
				}
				assert!(is_searchable("dock") && is_searchable("turn off dock"));
				let Index = Index::new(Docs);
				for D in Docs {
					let Found = Index.search(&D.title).first().map(|H| Docs[H.index].title.as_str());
					assert_eq!(Found, Some(D.title.as_str()), "{:?} in {Lang:?}", D.title);
				}
			});
		}
	}

	#[test]
	fn the_results_are_grouped_by_page() {

		let Found = [('a', false), ('b', false), ('a', false), ('a', true), ('a', false), ('a', false), ('a', false), ('a', false), ('c', true), ('b', false)];
		let G = groups(&Found);
		assert_eq!(G.iter().map(|G| (G.key, G.partly)).collect::<Vec<_>>(), [('a', false), ('b', false), ('a', true), ('c', true)]);
		assert_eq!(G[0].rows, [0, 2, 4, 5, 6]);
		assert_eq!((G[0].more, G[0].first_hidden), (1, Some(7)));
		assert_eq!((G[1].rows.clone(), G[1].more), (vec![1, 9], 0));
		assert_eq!(G[2].rows, [3]);
		assert!(groups::<char>(&[]).is_empty());

	}

	#[test]
	fn the_words_found_are_marked_and_a_miss_has_near_titles() {

		let Text = "Show thumbnails in the List layout";
		let M: Vec<&str> = marks(Text, "thumbnials list").into_iter().map(|R| &Text[R]).collect();
		assert_eq!(M, ["thumbnails", "List"]);
		let Docs = vec![Doc { title: "Show thumbnails".into(), ..Default::default() }, Doc { title: "Folder tree".into(), ..Default::default() }];
		assert_eq!(nearest(&Docs, "thumbnale", 3), [0]);
		assert!(nearest(&Docs, "zzzz", 3).is_empty());

	}
}
