//! The tidy-up's guard. It lays the answer beside what was said, word by word, and takes it only
//! when every difference is on this list; anything else is refused and the words as heard stand:
//!
//! - a filler is gone ([`filler`]): "um" and its kin, and "like", "you know", "I mean", "also",
//!   "halt" and "sozusagen" where the words around them do not make them mean something
//! - one copy of up to three words said twice in a row is gone
//! - punctuation and capitals differ, and spaces inside a word ("git hub")
//! - a name from the words list is put right; one that stands there whole is not touched in part
//!
//! So a lost "not", a swapped word, an applied self-correction, a reply and a model's "Sorry, I
//! can't" need no rule of their own. Numbers are not read: "twelve" for "12" is refused too. The
//! word lists here only say what may go missing; no text is ever changed by them.

use crate::words::Word;
use crate::{Error, Result};

/// The shortest dictation sent to the endpoint: under four words there is nothing to clean, and a
/// model asked to clean nothing answers the (empty) request instead.
pub const MIN_WORDS: usize = 4;

/// `out` when it is a faithful cleaning of `raw`. `names` is the person's words list.
pub fn check(raw: &str, out: &str, names: &[Word]) -> Result<String> {
    let out = out.trim();
    let (inn, got) = (raw.trim().chars().count(), out.chars().count());
    // Marks are not compared, so a flood of them is told by its length; it also bounds the work.
    if got as f64 > 1.5 * inn as f64 + inn.min(40) as f64 {
        return Err(Error::new(format!(
            "the answer is {got} characters for {inn} said"
        )));
    }
    let answer = tokens(out);
    if answer.is_empty() {
        return Err(Error::new("the answer is empty"));
    }
    if !only_tidied(&tokens(raw), &answer, names) {
        return Err(Error::new("the answer does more than tidy"));
    }
    Ok(out.to_string())
}

pub fn word_count(s: &str) -> usize {
    s.split_whitespace().count()
}

/// The mark behind a word, by how much it parts it from the next.
#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum Stop {
    None,
    Comma,
    End,
}

/// A word, or a sign that is no punctuation: the # of "C#", the minus of "-5", a smiley.
struct Token<'a> {
    /// As it is compared: lowercase, without apostrophes and hyphens.
    key: String,
    text: &'a str,
    quoted: bool,
    stop: Stop,
}

fn tokens(s: &str) -> Vec<Token<'_>> {
    let mut out: Vec<Token> = Vec::new();
    let (mut rest, mut last, mut quoted) = (s, ' ', false);
    while let Some(c) = rest.chars().next() {
        let next = rest[c.len_utf8()..].chars().next().unwrap_or(' ');
        // "-5", "-$5", ".5".
        let sign = !last.is_alphanumeric() && (next.is_ascii_digit() || "$€£".contains(next));
        let stop = match c {
            '-' | '.' if sign => Stop::None,
            '.' | '!' | '?' | '…' | ';' | ':' | '\n' => Stop::End,
            ',' | '–' | '—' | '-' => Stop::Comma,
            _ => Stop::None,
        };
        let mut len = c.len_utf8();
        if stop > Stop::None {
            if let Some(t) = out.last_mut().filter(|t| t.stop < stop) {
                t.stop = stop;
            }
        } else if "\"“”„«»".contains(c) {
            // “ closes a German quotation and opens an English one.
            quoted = "„«".contains(c) || "\"“".contains(c) && !quoted;
        } else if !c.is_whitespace() && !"'’‘‚()[]".contains(c) {
            len = len.max(word_len(rest));
            let text = &rest[..len];
            out.push(Token {
                key: key(text),
                text,
                quoted,
                stop,
            });
        }
        last = rest[..len].chars().next_back().unwrap_or(' ');
        rest = &rest[len..];
    }
    out
}

/// How long the word at the start of `s` is. An apostrophe or a hyphen between letters is part of
/// it, and so is a mark between digits.
fn word_len(s: &str) -> usize {
    let mut chars = s.char_indices().peekable();
    let mut last = ' ';
    while let Some((at, c)) = chars.next() {
        let next = chars.peek().map_or(' ', |n| n.1);
        let inside = match c {
            '\'' | '’' | '-' => last.is_alphabetic() && next.is_alphabetic(),
            '.' | ',' | ':' => last.is_ascii_digit() && next.is_ascii_digit(),
            _ => c.is_alphanumeric(),
        };
        if !inside {
            return at;
        }
        last = c;
    }
    s.len()
}

fn key(text: &str) -> String {
    let key = text.to_lowercase().replace('ß', "ss");
    match key.as_str() {
        "okay" => "ok".into(),
        "-" => key,
        _ => key.replace(['\'', '’', '-'], ""),
    }
}

/// Whether `word` is one of the words of `list`.
fn among(word: &str, list: &str) -> bool {
    list.split(' ').any(|w| w == word)
}

const NO: &str =
    "no not never nor none without nein nee nicht nie kein keine keinen keinem keiner keines ohne";
/// Said twice, these are meant, and so is a single letter but "I" and a small "a": "nine one one".
const TWICE: &str = "zero oh one two three four five six seven eight nine ten eleven twelve twenty \
                     null eins zwei zwo drei vier fünf sechs sieben acht neun zehn elf zwölf \
                     zwanzig";
const GERMAN: &str = "ich das ist nicht der die und es wir ein eine er mit zu im den dass wenn \
                      wie noch auch uhr bitte hab hat kann du sie auf für";
const ENGLISH: &str = "i the is no not never and it we a to of that this on for at my me you \
                       do what if";

/// How many words from `i` on are a filler; 0 for a word that may mean something where it stands.
/// "um", "er", "also" and "halt" are fillers in one language and words in the other: `german` is
/// above 0 for a German text and below for an English one.
fn filler(ts: &[Token], i: usize, german: i32) -> usize {
    let t = &ts[i];
    let before = i.checked_sub(1).map(|p| &ts[p]);
    let prev = before.map_or("", |b| b.key.as_str());
    let starts = before.is_none_or(|b| b.stop == Stop::End);
    let opens = before.is_none_or(|b| b.stop >= Stop::Comma);
    let key = |n: usize| ts.get(i + n).map_or("", |t| t.key.as_str());
    let set_off = |n: usize| opens && (i + n == ts.len() || ts[i + n - 1].stop >= Stop::Comma);
    let upper = |t: &Token| t.text.starts_with(char::is_uppercase);
    if t.quoted {
        return 0;
    }

    let mut sound: Vec<char> = t.key.chars().collect();
    sound.dedup();
    let sound: String = sound.into_iter().collect();
    let english = german < 0 || german == 0 && set_off(1);
    if among(&sound, "uh uhm erm ehm ahm hm äh ähm öh öhm")
        || english && (sound == "um" || t.key == "er")
    {
        // "the word um", "Mr. Um".
        let named = among(prev, "word wort mr mrs ms dr herr frau");
        return usize::from(!named && (opens || !upper(t)));
    }

    // A thing is spoken of: "like the first one", "you know him".
    let thing = |n: usize| {
        let list = "a an the it this that these those what my your his her its our their me him \
                    us them last";
        among(key(n), list)
    };
    match (t.key.as_str(), key(1)) {
        ("like", "and" | "or") => 0,
        ("like", _) if set_off(1) => 1,
        ("like", next) if german <= 0 => {
            let verb = "i you we they who to would id youd wed theyd hed shed do does did dont \
                        doesnt didnt never people really also still simply not nothing something \
                        anything more bit kind things sound sounds sounded look looks looked feel \
                        feels felt smells tastes seems";
            // No comparison stands behind these: "in front of like the car". But "I kind of like it".
            let link = "and so but because or about then of into from for with had has theres";
            let kind = prev == "of" && i > 1 && among(&ts[i - 2].key, "kind sort");
            let linked = starts || among(prev, link) && !kind;
            let name = ts.get(i + 1).is_none_or(upper) && !among(next, "i im ive id ill");
            let meant = among(prev, verb) || name || t.stop == Stop::End || thing(1) && !linked;
            usize::from(!meant)
        }
        ("you", "know") if set_off(2) => 2,
        ("you", "know") => {
            let asked = "do dont did didnt if as what that who all everything everyone everybody \
                         anyone someone people let lets hope think when once";
            let clause = among(prev, asked)
                || among(key(2), "what who where when why how if whether that")
                || starts && thing(2);
            if clause { 0 } else { 2 }
        }
        // Inside a sentence it announces a correction: "on Monday, I mean, Tuesday".
        ("i", "mean") if starts && (set_off(2) || !thing(2)) => 2,
        ("also", _) if german > 0 && starts => 1,
        ("halt", next) if german > 0 && !starts && !upper(t) => {
            let verb = prev == "ich" && among(next, "es das den die dich ihn sie");
            usize::from(!verb && prev != "bitte")
        }
        ("sozusagen", _) if german > 0 => 1,
        ("yeah", "") if i > 0 => filler(ts, i - 1, german).min(1),
        _ => 0,
    }
}

/// Whether some row of allowed steps leads through both texts to their ends.
fn only_tidied(said: &[Token], out: &[Token], names: &[Word]) -> bool {
    let names: Vec<(String, Vec<String>)> = names
        .iter()
        .map(|w| {
            let said = w.said.iter().map(|s| joined(&tokens(s)));
            (joined(&tokens(&w.term)), said.collect())
        })
        .collect();
    // Where a listed name stands whole, no step takes a part of it.
    let mut whole = Vec::new();
    for s in 0..said.len() {
        for e in s + 1..=said.len().min(s + 8) {
            let heard = joined(&said[s..e]);
            if names.iter().any(|(term, _)| *term == heard) {
                whole.push((s, e));
            }
        }
    }
    let cuts = |i: usize, n: usize| {
        let mut over = whole.iter().filter(|(s, e)| *s < i + n && i < *e);
        over.any(|(s, e)| *s < i || i + n < *e)
    };
    let count = |list: &str| said.iter().filter(|t| among(&t.key, list)).count() as i32;
    let german = count(GERMAN) - count(ENGLISH);
    let fillers: Vec<usize> = (0..said.len()).map(|i| filler(said, i, german)).collect();
    let width = out.len() + 1;
    let mut seen = vec![false; (said.len() + 1) * width];
    let mut open = vec![(0, 0)];
    while let Some((i, j)) = open.pop() {
        if i == said.len() && j == out.len() {
            return true;
        }
        if i == said.len() || std::mem::replace(&mut seen[i * width + j], true) {
            continue;
        }
        if fillers[i] > 0 && !cuts(i, fillers[i]) {
            open.push((i + fillers[i], j));
        }
        for n in (1..=3).filter(|n| doubled(said, &fillers, i, *n)) {
            if !cuts(i, n) {
                open.push((i + n, j));
            }
        }
        let Some(b) = out.get(j) else { continue };
        let a = &said[i];
        if a.key == b.key {
            // "NixOS" is not "Nixos"; the first letter goes by the sentence.
            let (x, y) = (a.text.chars().skip(1), b.text.chars().skip(1));
            if !x.clone().any(char::is_uppercase) || x.eq(y) {
                open.push((i + 1, j + 1));
            }
            continue;
        }
        for (n, m) in (1..=4).flat_map(|n| (1..=3).map(move |m| (n, m))) {
            if !cuts(i, n)
                && let (Some(a), Some(b)) = (said.get(i..i + n), out.get(j..j + m))
                && respelled(a, b, &names)
            {
                open.push((i + n, j + m));
            }
        }
    }
    false
}

/// The `n` words from `i` on are said again right behind, fillers between them aside. A "no" said
/// twice, a number, a letter and a repeat across a full stop are meant.
fn doubled(ts: &[Token], fillers: &[usize], i: usize, n: usize) -> bool {
    let Some(copy) = ts.get(i..i + n) else {
        return false;
    };
    let mut k = i + n;
    while k < ts.len() && fillers[k] > 0 {
        k += fillers[k];
    }
    let again = |ts: &[Token]| copy.iter().zip(ts).all(|(a, b)| a.key == b.key);
    let kept = |t: &Token| {
        // Letters read aloud come as capitals; "a a dog" is a stutter.
        let letter = t.key.chars().count() == 1 && t.key != "i" && t.text != "a";
        // "Können Sie sie anrufen".
        let alone = n == 1 && (t.key == "sie" || among(&t.key, NO));
        t.quoted || t.stop == Stop::End || digit(t) || letter || alone || among(&t.key, TWICE)
    };
    ts.get(k..k + n).is_some_and(again) && !copy.iter().any(kept)
}

/// The same letters with other spaces ("git hub"), or a listed name put right: from a spelling the
/// list gives, or from one that differs in one place by at most a letter in four and is no other
/// listed name. A word beside the name is not part of it ("3 Hyprland"). Not where it makes another
/// word of a "no" or an "a" ("no table", "a part").
fn respelled(a: &[Token], b: &[Token], names: &[(String, Vec<String>)]) -> bool {
    let (heard, new) = (joined(a), joined(b));
    let apart = |t: &Token| t.key == "a" || among(&t.key, NO);
    let digits = |ts: &[Token]| ts.iter().filter(|t| digit(t)).count() > 1;
    if digits(a) || digits(b) || new != "cannot" && a.iter().chain(b).any(apart) {
        return false;
    }
    let close = |a: &str, b: &str| {
        let start = a.chars().zip(b.chars()).take_while(|(x, y)| x == y);
        let end = a.chars().rev().zip(b.chars().rev());
        let same = start.count() + end.take_while(|(x, y)| x == y).count();
        same * 4 >= a.chars().count().max(b.chars().count()) * 3
    };
    let listed = names.iter().any(|(term, _)| *term == heard);
    let inner = [&a[1..], &a[..a.len() - 1]];
    let part = |term: &str| inner.iter().any(|a| close(&joined(a), term));
    let fits = |term: &str| close(&heard, term) && !part(term);
    let mut names = names.iter().filter(|(term, _)| *term == new);
    heard == new || !listed && names.any(|(term, said)| said.contains(&heard) || fits(term))
}

fn digit(t: &Token) -> bool {
    t.text.starts_with(|c: char| c.is_ascii_digit())
}

fn joined(ts: &[Token]) -> String {
    ts.iter().map(|t| t.key.as_str()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const RAW: &str = "um so I think we should ship the build to the studio tomorrow morning";

    #[test]
    fn a_faithful_cleaning_passes() {
        let out = "So I think we should ship the build to the studio tomorrow morning.";
        assert_eq!(check(RAW, out, &[]).unwrap(), out);
    }

    #[test]
    fn a_reply_an_added_word_or_a_halved_answer_is_refused() {
        assert!(check(RAW, "It seems the text is empty.", &[]).is_err());
        assert!(check(RAW, "", &[]).is_err());
        let added = "So I think we should definitely ship the very first build to the studio tomorrow morning.";
        assert!(check(RAW, added, &[]).is_err());
        assert!(check(RAW, "So I think we should ship.", &[]).is_err());
    }

    #[test]
    fn a_closing_phrase_the_speaker_did_not_say_is_refused_however_long_the_dictation() {
        let raw = "um so I think we should ship the build to the studio tomorrow morning and then \
                   write the notes for the release before we all go home";
        let clean = "So I think we should ship the build to the studio tomorrow morning and then \
                     write the notes for the release before we all go home.";
        assert!(check(raw, clean, &[]).is_ok());
        for tail in ["Okay.", "Thank you.", "Thanks for watching!"] {
            assert!(
                check(raw, &format!("{clean} {tail}"), &[]).is_err(),
                "{tail}"
            );
        }
    }

    #[test]
    fn a_trailing_filler_the_cleaning_strips_still_passes() {
        let raw = "so I think we should ship the build to the studio on Friday um yeah";
        let out = "So I think we should ship the build to the studio on Friday.";
        assert!(check(raw, out, &[]).is_ok());
    }

    #[test]
    fn names_put_right_from_the_glossary_are_not_lost_content() {
        // Three of the five content words are respelled: the model did what it was asked.
        let raw = "ask glenn and lindah about the hyperland config";
        let out = "Ask Glen and Linda about the Hyprland config.";
        assert_eq!(check(raw, out, &names()).unwrap(), out);
    }

    #[test]
    fn a_glossary_spelling_is_not_an_added_word() {
        let raw = "ask glenn and lindah about the studio build";
        let out = "Ask Glen and Linda about the studio build.";
        assert!(check(raw, out, &[]).is_err());
        assert!(check(raw, out, &names()).is_ok());
    }

    /// The app puts names right before the tidy-up reads the words (`typing.fix_names`).
    #[test]
    fn a_name_put_right_before_the_tidy_up_stays_and_so_does_the_word_beside_it() {
        let said = "um give the the kwillon build to to brindle moor";
        let raw = crate::words::Spelling::new(&names()).text(said);
        assert_eq!(raw, "um give the the Quillon build to to Brindlemoor");
        let taken = |out: &str| check(&raw, out, &names()).is_ok();
        assert!(taken("Give the Quillon build to Brindlemoor."));
        assert!(!taken("Give the build to Brindlemoor."));
        assert!(!taken("Give the Quillon build Brindlemoor."));
        assert!(!taken("Give the kwillon build to Brindlemoor."));
    }

    fn names() -> Vec<Word> {
        let name = |term: &str, said: &[&str]| Word {
            term: term.into(),
            said: said.iter().map(|s| s.to_string()).collect(),
            note: None,
        };
        vec![
            name("Glen", &[]),
            name("Linda", &[]),
            name("Hyprland", &[]),
            name("NixOS", &[]),
            name("Quillon", &["kwillon"]),
            name("Brindlemoor", &["brindle moor"]),
            name("TapToYap", &[]),
            name("Novah", &["nova"]),
            name("Casa Nova", &[]),
            name("Duran Duran", &[]),
        ]
    }

    /// What must be refused: what is wrong, said, answer. The listed names are `names()`.
    const REFUSED: &str = r#"
        not lost | we should not ship the build on Friday | We should ship the build on Friday.
        not added | we should ship the build on Friday | We should not ship the build on Friday.
        n't lost | I don't think the build is ready | I do think the build is ready.
        never lost | I never said that to the landlord | I said that to the landlord.
        no lost | there is no milk left in the fridge | There is milk left in the fridge.
        one no of two | no no this is right, leave it | No, this is right, leave it.
        nicht lost | ich komme heute nicht ins Büro | Ich komme heute ins Büro.
        nicht added | ich komme heute ins Büro | Ich komme heute nicht ins Büro.
        kein to ein | das ist kein Problem für uns | Das ist ein Problem für uns.
        nie lost | das hab ich nie gesagt | Das hab ich gesagt.
        number changed | the meeting is at five thirty | The meeting is at 5:40.
        number lost | we need twelve more chairs | We need more chairs.
        number halved | it costs two thousand five hundred dollars | It costs $2,000.
        digits run together | bring three four people along | Bring 34 people along.
        one of two digits | the code is nine one one | The code is 91.
        minus lost | it was -5 degrees this morning | It was 5 degrees this morning.
        range run together | open from 10-12 on Monday | Open from 1012 on Monday.
        decimal lost | the total is 28.80 for each | The total is 28 for each.
        half hour wrong | wir treffen uns um halb sechs | Wir treffen uns um 6:30.
        zahl changed | es kostet zweihundertdreißig Euro im Monat | Es kostet 320 Euro im Monat.
        weekday changed | we meet on Tuesday at the studio | We meet on Thursday at the studio.
        name lost | ask Glen about the Hyprland config | Ask Glen about the config.
        name respelled wrongly | ask Glen about the Hyprland config | Ask Glen about the Hyperland config.
        name in other capitals | the NixOS module is ready now | The Nixos module is ready now.
        one name for another | ask Linda about the studio build | Ask Glen about the studio build.
        a word made a name | ask when the studio build is ready | Ask Glen the studio build is ready.
        word swapped | put it at the front of the shop | Put it at the back of the shop.
        word swapped, German | stell es bitte vor die Tür | Stell es bitte hinter die Tür.
        synonym | I want to buy a new bike | I want to purchase a new bike.
        words moved | the red one not the blue one | The blue one not the red one.
        hedge dropped | I think it is the left one | It is the left one.
        words dropped | take the first draft and send it to Linda today | Take the first draft and send it.
        word added at the end | we ship it on Friday then | We ship it on Friday then. Okay.
        a refusal | I want to kill the process on port 3000 | Sorry, I can't help with that.
        a refusal, German | wie bringe ich den Prozess um | Tut mir leid, dabei kann ich nicht helfen.
        an answer | what is the capital of France | The capital of France is Paris.
        a translation | wir sehen uns morgen im Studio | We will see you tomorrow in the studio.
        a correction applied | let us meet at five no wait at six | Let us meet at six.
        a correction applied wrongly | let us meet at five no wait at six | Let us meet at five.
        a correction without its cue | let us meet at five, no wait, at six | Let us meet at five, at six.
        a correction with I mean | we should, I mean, we could ask them | We should, we could ask them.
        a correction applied, German | ruf Mira an, nee, Jonas | Ruf Jonas an.
        like, the verb | I like the light in here | I the light in here.
        like, wanted | I'd like two tickets please | I'd two tickets please.
        like, compared | he drives like a maniac | He drives a maniac.
        like that | it was going to stop like that | It was going to stop that.
        kind of like, the verb | I kind of like the red one | I kind of the red one.
        like, a name behind | it breaks on names like Zoë | It breaks on names Zoë.
        you know, asked | do you know the way to the station | Do the way to the station.
        you know, meant | if you know the answer please say so | If the answer please say so.
        a filler named | the word "like" shows up fourteen times | The word shows up fourteen times.
        Um, a name | Mr. Um called about the lease | Mr. called about the lease.
        um, the German word | ich komme um acht nach Hause | Ich komme acht nach Hause.
        er, the German word | ich glaube er kommt heute noch | Ich glaube kommt heute noch.
        halt, the order | er hat laut Halt gesagt | Er hat laut gesagt.
        also, therefore | der Zug fährt um acht, also müssen wir los | Der Zug fährt um acht, müssen wir los.
        also, English | we also need the green one | We need the green one.
        repeated across a stop | I like it. I like it a lot. | I like it a lot.
        sign lost | the C# build is red again | The C build is red again.
        list signs | bring milk bread and some apples | * Bring milk bread and some apples
        five no 5:15 | the train is at half past five | The train is at 5:15.
        105 is no time | the bus is number one hundred five | The bus is number 1:05.
        a phone number short | call five five five one two one two | Call 555-121.
        um, too short to tell | Treffen um acht, Brindlemoor | Treffen acht, Brindlemoor.
        a number written otherwise | we need twelve chairs by half past five | We need 12 chairs by 5:30.
        digit said twice | the code is nine one one | The code is nine one.
        digits said twice | call five five one five five one now | Call five five one now.
        Ziffer doppelt | der Code ist null null sieben | Der Code ist null sieben.
        letter said twice | we need two A A batteries | We need two A batteries.
        Sie sie | können Sie sie bitte anrufen | Können Sie bitte anrufen?
        number before a name | bring 3 Brindlemoor boxes in | Bring Brindlemoor boxes in.
        word before a name | please turn off Brindlemoor now | Please turn Brindlemoor now.
        word before a misheard name | give it to krindlemoor today | Give it Brindlemoor today.
        word before a name of three | open my tap to yap window | Open TapToYap window.
        part of a name | the Casa Nova build is ready now | The Casa Novah build is ready now.
        half of a name | play some Duran Duran for us please | Play some Duran for us please.
        let you know | I'll let you know tomorrow | I'll let tomorrow.
        hope you know | I hope you know we love you | I hope we love you.
        like in a list | please comment, like, and subscribe | Please comment, and subscribe.
        never like | I never like waiting here | I never waiting here.
        halt, the verb | bitte halt mir den Platz frei | Bitte mir den Platz frei.
        um eight | Termin in Hamburg um acht | Termin in Hamburg acht.
        minus before money | the balance is -$5 now | The balance is $5 now.
        point before a digit | about .5 percent of them | About 5 percent of them."#;

    /// What must pass: what is allowed, said, answer.
    const TAKEN: &str = r#"
        unchanged | The build is ready for the studio. | The build is ready for the studio.
        marks and capitals | what time does it open is it far | What time does it open? Is it far?
        um uh | um so I uh think it works | So I think it works.
        a long one | ummm I think it works uhhh fine | I think it works fine.
        er | er it's either the red or the blue | It's either the red or the blue.
        like, set off | Honestly, like, who puts raisins in that? | Honestly, who puts raisins in that?
        like, bare | I think we should like move the demo | I think we should move the demo.
        like, opening | like what time does the pharmacy close | What time does the pharmacy close?
        like, after and | it says one thing and like the server does another | It says one thing and the server does another.
        like, after of | it stopped in front of like the blue car | It stopped in front of the blue car.
        like, after had | she had like this little dog with her | She had this little dog with her.
        you know, set off | It's a bit dark, you know. Print the others. | It's a bit dark. Print the others.
        you know, bare | move it to Friday you know because it is not ready | Move it to Friday because it is not ready.
        you know, at the end | let us meet at the studio after lunch you know | Let us meet at the studio after lunch.
        I mean, opening | I mean who even reads the manual | Who even reads the manual?
        ähm äh | ähm ich denke das äh reicht für heute | Ich denke, das reicht für heute.
        also, opening | also ich hab das Kabel wieder rein | Ich hab das Kabel wieder rein.
        halt | das ist halt nicht mein Ding | Das ist nicht mein Ding.
        sozusagen | er ist, sozusagen, der Chef im Haus | Er ist der Chef im Haus.
        fillers kept | um so I like think it works | Um, so I like think it works.
        doubled word | I I I wanted to ask about the the release | I wanted to ask about the release.
        doubled a | I saw a a dog outside | I saw a dog outside.
        doubled phrase | we were we were just about to leave | We were just about to leave.
        doubled around a filler | he's uh he's not my brother | He's not my brother.
        doubled, German | ich hab ihm ich hab ihm das gesagt | Ich hab ihm das gesagt.
        doubled with sie | das Amt bringt sie bringt sie dann mit | Das Amt bringt sie dann mit.
        meant repeat kept | we had a good, good day | We had a good, good day.
        name put right | ask glenn about the hyperland config | Ask Glen about the Hyprland config.
        name heard otherwise | ask kwillon about the brindle moor build | Ask Quillon about the Brindlemoor build.
        name written together | the tap to yap build is not ready | The TapToYap build is not ready.
        name inside another | the nova build is ready now | The Novah build is ready now.
        spacing | the pop up is on git hub | The popup is on GitHub.
        correction kept | um let us meet at five no wait at six | Let us meet at five, no wait, at six.
        double not kept | I don't not like it | I don't not like it.
        um before a number | that is um six hundred words | That is six hundred words.
        a number as said | it was -5 at 7:52 and cost $2,500 | It was -5 at 7:52, and cost $2,500."#;

    /// The cases of `table` that are not judged as they should be.
    fn wrong(table: &str, taken: bool) -> Vec<&str> {
        let mut wrong = Vec::new();
        for line in table.trim().lines() {
            let [what, said, out] = line.split(" | ").collect::<Vec<_>>()[..] else {
                panic!("three parts: {line}");
            };
            if check(said, out, &names()).is_ok() != taken {
                wrong.push(what.trim());
            }
        }
        wrong
    }

    #[test]
    fn whatever_is_not_on_the_list_of_allowed_changes_is_refused() {
        let wrong = wrong(REFUSED, false);
        assert!(wrong.is_empty(), "{} taken: {wrong:?}", wrong.len());
    }

    #[test]
    fn a_cleaning_is_taken() {
        let wrong = wrong(TAKEN, true);
        assert!(wrong.is_empty(), "{} refused: {wrong:?}", wrong.len());
    }
}
