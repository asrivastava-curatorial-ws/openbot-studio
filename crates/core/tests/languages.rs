//! Every language file has to work with everything the engine reads: yes and no, numbers, dates, times.

use openbot_core::detect;
use openbot_core::expr::{days_from_civil, Clock};
use openbot_core::text::{length, phrase_match, split_sentences, terms, topic_match};
use openbot_core::values::{date, number, time};
use openbot_core::{Bot, Engine, Event, Input, Pack, Packs};
use serde_json::json;

fn bot(lang: &str) -> Bot {
    serde_json::from_value(json!({
        "id": "t", "name": "T", "languages": [lang], "defaultLanguage": lang, "autoLanguage": false,
        "nodes": {
            "start": { "id": "start", "type": "start" },
            "q": { "id": "q", "type": "question", "data": { "text": { lang: "?" }, "var": "a", "expect": "yesno", "tries": 2 } },
            "y": { "id": "y", "type": "message", "data": { "texts": [{ lang: "went yes" }] } },
            "n": { "id": "n", "type": "message", "data": { "texts": [{ lang: "went no" }] } }
        },
        "edges": {
            "1": { "id": "1", "from": "start", "port": "next", "to": "q" },
            "2": { "id": "2", "from": "q", "port": "yes", "to": "y" },
            "3": { "id": "3", "from": "q", "port": "no", "to": "n" }
        }
    }))
    .unwrap()
}

#[test]
fn yes_and_no_in_every_language() {
    let packs = Packs::default();
    let mut wrong = Vec::new();
    for pack in packs.all() {
        let bot = bot(&pack.code);
        let engine = Engine::new(&bot, &packs, Clock::default());
        let go = |text: &str| {
            let mut s = engine.session("x", &pack.code, 1);
            engine.advance(&mut s, Input::Start);
            let step = engine.advance(&mut s, Input::Text { text: text.into() });
            step.events.iter().find_map(|e| match e {
                Event::Message(m) if m.text.starts_with("went") => Some(m.text.clone()),
                _ => None,
            })
        };
        let said = |list: &[String], own: &str| list.iter().cloned().chain([pack.strings[own].clone()]).collect::<Vec<_>>();
        for (list, want) in [(said(&pack.yes, "yes"), "went yes"), (said(&pack.no, "no"), "went no")] {
            for word in list {
                if go(&word).as_deref() != Some(want) {
                    wrong.push(format!("{} {word:?} should have {want}", pack.code));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn greetings_and_thanks_in_every_language() {
    let packs = Packs::default();
    let mut wrong = Vec::new();
    for pack in packs.all() {
        let bot: Bot = serde_json::from_value(json!({
            "id": "t", "name": "T", "languages": [&pack.code], "defaultLanguage": &pack.code,
            "nodes": {
                "start": { "id": "start", "type": "start" },
                "r": { "id": "r", "type": "route", "data": { "intents": [{ "id": "i", "label": "I", "phrases": ["steam engine"] }] } }
            },
            "edges": { "1": { "id": "1", "from": "start", "port": "next", "to": "r" }, "2": { "id": "2", "from": "r", "port": "else", "to": "r" } }
        }))
        .unwrap();
        let engine = Engine::new(&bot, &packs, Clock::default());
        let after = |before: &[&str], text: &str| {
            let mut s = engine.session("x", &pack.code, 1);
            engine.advance(&mut s, Input::Start);
            before.iter().for_each(|t| {
                engine.advance(&mut s, Input::Text { text: (*t).into() });
            });
            let step = engine.advance(&mut s, Input::Text { text: text.into() });
            step.events.into_iter().find_map(|e| if let Event::Message(m) = e { Some(m.text) } else { None })
        };
        let mut check = |before: &[&str], word: &str, key: &str| {
            let got = after(before, word);
            if got.as_ref() != Some(&pack.strings[key]) {
                wrong.push(format!("{} {word:?} should be answered with {key}, not {got:?}", pack.code));
            }
        };
        pack.greet.iter().for_each(|w| check(&[], w, "hello"));
        pack.thank.iter().for_each(|w| check(&[], w, "welcome"));
        pack.exit.iter().filter(|w| !pack.thank.contains(w)).for_each(|w| check(&["x", "y"], w, "bye"));
        check(&["x"], &pack.strings["thanks"], "welcome");
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn every_example_of_a_date_and_a_time_is_understood() {
    let packs = Packs::default();
    let today = days_from_civil((2026, 12, 22));
    let mut wrong = Vec::new();
    for p in packs.all() {
        let list = [p, packs.get("en")];
        let day = date(&p.strings["retryDate"], &list, today);
        if day != Some((2026, 12, 25)) {
            wrong.push(format!("{} {:?} gives {day:?}", p.code, p.strings["retryDate"]));
        }
        let at = time(&p.strings["retryTime"], &list, None, None);
        if at.as_deref() != Some("15:30") {
            wrong.push(format!("{} {:?} gives {at:?}", p.code, p.strings["retryTime"]));
        }
        // What the bot reads out, it can also read back.
        if let Some(said) = openbot_core::values::say_date((2027, 2, 14), p) {
            let back = date(&said, &list, today);
            if back != Some((2027, 2, 14)) {
                wrong.push(format!("{} says {said:?}, and reads {back:?}", p.code));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn number_words_are_read_back() {
    let packs = Packs::default();
    let mut wrong = Vec::new();
    for p in packs.all() {
        let Some(n) = &p.numbers else { continue };
        for (v, word) in n.words.iter().enumerate() {
            let got = number(word, &[p]);
            if got != Some(v as f64) {
                wrong.push(format!("{} {word:?} is {v}, not {got:?}", p.code));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_question_tells_its_language() {
    let packs = Packs::default();
    let all: Vec<&str> = packs.all().map(|p: &Pack| p.code.as_str()).collect();
    let mut wrong = Vec::new();
    let samples = [
        ("en", "Where can I buy a ticket for tomorrow?"),
        ("es", "¿Dónde puedo comprar una entrada para mañana?"),
        ("pt", "Onde posso comprar um ingresso para amanhã?"),
        ("fr", "Où puis-je acheter un billet pour demain ?"),
        ("de", "Wo kann ich eine Karte für morgen kaufen?"),
        ("it", "Dove posso comprare un biglietto per domani?"),
        ("nl", "Waar kan ik een kaartje voor morgen kopen?"),
        ("sv", "Var kan jag köpa en biljett till i morgon?"),
        ("pl", "Gdzie mogę kupić bilet na jutro?"),
        ("cs", "Kde si mohu koupit lístek na zítřek?"),
        ("hu", "Hol vehetek jegyet holnapra?"),
        ("tr", "Yarın için bileti nereden alabilirim?"),
        ("ro", "Unde pot cumpăra un bilet pentru mâine?"),
        ("fi", "Mistä voin ostaa lipun huomiseksi?"),
        ("vi", "Tôi có thể mua vé cho ngày mai ở đâu?"),
        ("id", "Di mana saya bisa membeli tiket untuk besok?"),
        ("sw", "Ninaweza kununua tiketi ya kesho wapi?"),
        ("ru", "Где я могу купить билет на завтра?"),
        ("uk", "Де я можу купити квиток на завтра?"),
        ("bg", "Къде мога да купя билет за утре?"),
        ("el", "Πού μπορώ να αγοράσω εισιτήριο για αύριο;"),
        ("he", "איפה אפשר לקנות כרטיס למחר?"),
        ("ar", "أين يمكنني شراء تذكرة ليوم غد؟"),
        ("fa", "از کجا می‌توانم برای فردا بلیت بخرم؟"),
        ("ur", "میں کل کے لیے ٹکٹ کہاں سے خرید سکتا ہوں؟"),
        ("hi", "मैं कल के लिए टिकट कहाँ से खरीद सकता हूँ?"),
        ("mr", "मी उद्यासाठी तिकीट कुठे खरेदी करू शकतो?"),
        ("ne", "म भोलिको लागि टिकट कहाँ किन्न सक्छु?"),
        ("bn", "আমি আগামীকালের টিকিট কোথায় কিনতে পারি?"),
        ("as", "মই কাইলৈৰ টিকট ক'ত কিনিব পাৰিম?"),
        ("gu", "હું આવતીકાલની ટિકિટ ક્યાંથી ખરીદી શકું?"),
        ("pa", "ਮੈਂ ਕੱਲ੍ਹ ਲਈ ਟਿਕਟ ਕਿੱਥੋਂ ਖਰੀਦ ਸਕਦਾ ਹਾਂ?"),
        ("or", "ମୁଁ କାଲି ପାଇଁ ଟିକେଟ କେଉଁଠାରୁ କିଣିପାରିବି?"),
        ("ta", "நாளைக்கான டிக்கெட்டை எங்கே வாங்கலாம்?"),
        ("te", "రేపటి టికెట్ నేను ఎక్కడ కొనగలను?"),
        ("kn", "ನಾಳೆಯ ಟಿಕೆಟ್ ಅನ್ನು ಎಲ್ಲಿ ಖರೀದಿಸಬಹುದು?"),
        ("ml", "നാളത്തേക്കുള്ള ടിക്കറ്റ് എവിടെ വാങ്ങാം?"),
        ("si", "හෙට සඳහා ටිකට් පතක් මිලදී ගත හැක්කේ කොහෙන්ද?"),
        ("th", "ฉันซื้อตั๋วสำหรับพรุ่งนี้ได้ที่ไหน"),
        ("km", "តើខ្ញុំអាចទិញសំបុត្រសម្រាប់ថ្ងៃស្អែកនៅឯណា?"),
        ("my", "မနက်ဖြန်အတွက် လက်မှတ် ဘယ်မှာ ဝယ်လို့ရမလဲ။"),
        ("lo", "ຂ້ອຍຊື້ປີ້ມື້ອື່ນໄດ້ຢູ່ໃສ?"),
        ("ko", "내일 표를 어디서 살 수 있나요?"),
        ("ja", "明日のチケットはどこで買えますか？"),
        ("zh", "明天的票在哪里可以买到？"),
        ("zh-Hant", "請問明天的票在哪裡可以買到？"),
        ("yue", "聽日嘅飛喺邊度可以買到呀？"),
        ("ka", "სად შემიძლია ხვალინდელი ბილეთის ყიდვა?"),
        ("hy", "Որտե՞ղ կարող եմ վաղվա տոմս գնել։"),
        ("am", "ለነገ ትኬት የት መግዛት እችላለሁ?"),
        ("sat", "ᱜᱟᱯᱟ ᱞᱟᱹᱜᱤᱫ ᱴᱤᱠᱮᱴ ᱚᱠᱟᱨᱮ ᱧᱟᱢᱚᱜᱼᱟ?"),
    ];
    for (want, text) in samples {
        let got = detect::language(text, &all, "xx", &packs);
        if got != Some(want) {
            wrong.push(format!("{want}: {got:?} for {text}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn matching_works_without_spaces_between_words() {
    let packs = Packs::default();
    let topics = |lists: &[&[&str]]| lists.iter().map(|l| l.iter().map(|s| s.to_string()).collect::<Vec<_>>()).collect::<Vec<_>>();
    for (lang, lists, asks) in [
        (
            "zh",
            [&["门票多少钱", "票价是多少"][..], &["洗手间在哪里", "厕所怎么走"], &["几点开门", "你们什么时候关门"]],
            [("请问一张门票要多少钱？", 0), ("附近有洗手间吗", 1), ("今天几点关门", 2)],
        ),
        (
            "ja",
            [&["入場料はいくらですか", "チケットの値段"][..], &["トイレはどこですか", "お手洗いの場所"], &["何時に開きますか", "閉館時間"]],
            [("大人の入場料を教えてください", 0), ("お手洗いを探しています", 1), ("閉館時間は何時ですか", 2)],
        ),
        (
            "th",
            [&["ตั๋วราคาเท่าไหร่", "ค่าเข้าชม"][..], &["ห้องน้ำอยู่ที่ไหน", "สุขาไปทางไหน"], &["เปิดกี่โมง", "เวลาปิด"]],
            [("ค่าเข้าชมสำหรับเด็กเท่าไหร่", 0), ("มีห้องน้ำไหม", 1), ("วันนี้เปิดกี่โมงครับ", 2)],
        ),
    ] {
        let lists = topics(&lists);
        let refs: Vec<&[String]> = lists.iter().map(Vec::as_slice).collect();
        let filler = packs.filler(lang);
        for (text, want) in asks {
            let scores = topic_match(text, &refs, &filler, false);
            let best = (0..3).max_by(|a, b| scores[*a].total_cmp(&scores[*b])).unwrap();
            assert!(best == want && scores[best] >= 0.5, "{lang} {text}: {scores:?} {:?}", terms(text, &filler));
        }
        let other = if lang == "zh" {
            "今天天气真好"
        } else if lang == "ja" {
            "今日は天気がいいですね"
        } else {
            "วันนี้อากาศดีมาก"
        };
        let scores = topic_match(other, &refs, &filler, false);
        assert!(scores.iter().all(|s| *s < 0.55), "{lang} {other}: {scores:?}");
    }
    assert_eq!(length("洗手间在哪里"), 3);
    assert_eq!(length("where is it"), 3);
}

#[test]
fn spelling_habits_do_not_matter() {
    let none = std::collections::HashSet::new();
    for (a, b) in [
        ("cuanto cuesta la entrada", "¿Cuánto cuesta la entrada?"),
        ("ve gia bao nhieu", "vé giá bao nhiêu"),
        ("où est l'entrée", "ou est l’entree"),
        ("wann ist geoffnet", "Wann ist geöffnet?"),
        ("بليت چند است", "بلیت چند است؟"),
        ("كم سعر التذكره", "كَمْ سِعْرُ التَّذْكِرَةِ"),
        ("כמה עולה הכרטיס", "כַּמָּה עוֹלֶה הַכַּרְטִיס"),
        ("пять билетов еще", "пять билетов ещё"),
        ("don't", "dont"),
    ] {
        let fit = phrase_match(a, b, &none);
        assert!(fit > 0.9, "{a} / {b}: {fit}");
    }
}

#[test]
fn sentences_end_in_every_script() {
    for (text, want) in [
        ("你好。欢迎来到博物馆！票价多少？", 3),
        ("「ようこそ。」どうぞ。", 2),
        ("خوش آمدید۔ ٹکٹ یہاں ملتا ہے۔", 2),
        ("مرحبا! كيف حالك؟ أهلا.", 3),
        ("Բարև։ Ողջույն։", 2),
        ("ሰላም። እንዴት ነህ፧", 2),
        ("ဟယ်လို။ နေကောင်းလား။", 2),
        ("Costs 3.50 rupees. Yes.", 2),
    ] {
        assert_eq!(split_sentences(text).len(), want, "{text}: {:?}", split_sentences(text));
    }
}

#[test]
fn spelt_out_numbers_are_read_back() {
    use openbot_core::text::spell_out;
    let packs = Packs::default();
    let mut wrong = Vec::new();
    let mut able = 0;
    for p in packs.all() {
        let Some(n) = p.numbers.as_ref().filter(|n| n.hundreds.len() == 9) else { continue };
        able += 1;
        let _ = n;
        for v in [100_u32, 105, 250, 999, 1000, 1015, 1250, 1999, 2000, 2026, 5000, 7300, 34_500, 45_671] {
            let said = spell_out(&v.to_string(), p);
            let got = number(&said, &[p]);
            if got != Some(f64::from(v)) {
                wrong.push(format!("{} {v} is said {said:?} and read {got:?}", p.code));
            }
        }
    }
    assert!(able >= 40, "{able}");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    let digits = |lang: &str, text: &str| spell_out(text, packs.get(lang));
    assert_eq!(digits("mni", "20"), "অনি ফুন");
    assert_eq!(digits("kn", "83"), "ಎಂಬತ್ತ್ಮೂರು");
    assert_eq!(digits("de", "2.5"), "zwei Komma fünf");
}
