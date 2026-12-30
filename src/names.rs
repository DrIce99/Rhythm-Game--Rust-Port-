//! Autore e titolo dei brani: dal nome del file quando contiene l'autore
//! ("Autore - Titolo"), altrimenti dai dettagli salvati dentro il file audio.

/// Dettagli letti dal file audio (ID3, MP4, Vorbis, RIFF).
#[derive(Default, Debug)]
pub struct Tags {
    pub title: Option<String>,
    pub artist: Option<String>,
}

/// Restituisce (autore, titolo); l'autore è vuoto se non si trova da nessuna parte.
pub fn resolve(stem: &str, tags: &Tags) -> (String, String) {
    let stem = tidy(stem);
    if let Some(r) = split(&stem) {
        return r;
    }
    let artist = tags.artist.as_deref().and_then(clean);
    match tags.title.as_deref().and_then(clean) {
        // nei file scaricati l'autore del tag è spesso chi ha caricato il brano o fatto il
        // remix, mentre quello vero sta nel titolo: "Britney Spears - Work Bitch (... Remix)"
        Some(t) => split(&t).unwrap_or_else(|| (artist.unwrap_or_default(), t)),
        None => (artist.unwrap_or_default(), stem),
    }
}

/// Toglie dal nome del file ciò che non è né autore né titolo.
fn tidy(stem: &str) -> String {
    let mut s = stem.trim().to_string();
    if s.contains("_-_") && !s.contains(' ') {
        s = s.replace('_', " "); // "Shirobon_-_FOX"
    }
    // genere davanti: "[Electro] - Autore - Titolo"
    if let Some((_, rest)) = s.strip_prefix('[').and_then(|r| r.split_once("] - ")) {
        s = rest.trim().to_string();
    }
    // numero di traccia: "03 - Titolo", "03. Titolo"
    let digits = s.chars().take_while(|c| c.is_ascii_digit()).count();
    if (1..=2).contains(&digits) {
        let rest = &s[digits..];
        if let Some(r) = rest.strip_prefix(" - ").or_else(|| rest.strip_prefix(". ")) {
            s = r.trim().to_string();
        }
    }
    if s.is_empty() { stem.to_string() } else { s }
}

fn split(s: &str) -> Option<(String, String)> {
    let (i, sep) = [" - ", " – ", " — "].iter().filter_map(|p| s.find(p).map(|i| (i, *p))).min()?;
    let (a, t) = (s[..i].trim(), s[i + sep.len()..].trim());
    // "Titolo - Radio Edit": il trattino introduce la versione, non il titolo
    const VERSIONS: [&str; 9] = ["radio edit", "original mix", "extended mix", "extended", "remastered", "live", "instrumental", "acoustic", "vip"];
    if a.is_empty() || t.is_empty() || VERSIONS.contains(&fold(t).as_str()) {
        return None;
    }
    Some((a.to_string(), t.to_string()))
}

/// Scarta i dettagli vuoti o segnaposto.
fn clean(s: &str) -> Option<String> {
    let s = s.replace('\0', " ").trim().to_string();
    let empty = ["", "unknown", "unknown artist", "various artists", "artista sconosciuto"];
    (!empty.contains(&fold(&s).as_str())).then_some(s)
}

/// Minuscole e senza accenti: "Inéz" e "inez" sono uguali per ricerca e ordine.
pub fn fold(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars().flat_map(|c| c.to_lowercase()) {
        o.push_str(match c {
            'à'..='å' | 'ā' | 'ă' | 'ą' => "a",
            'æ' => "ae",
            'ç' | 'ć' | 'č' => "c",
            'ď' | 'đ' => "d",
            'è'..='ë' | 'ē' | 'ė' | 'ę' | 'ě' => "e",
            'ğ' => "g",
            'ì'..='ï' | 'ī' | 'į' | 'ı' => "i",
            'ł' => "l",
            'ñ' | 'ń' | 'ň' => "n",
            'ò'..='ö' | 'ø' | 'ō' | 'ő' => "o",
            'œ' => "oe",
            'ř' => "r",
            'ś' | 'ş' | 'š' | 'ș' => "s",
            'ß' => "ss",
            'ť' | 'ț' => "t",
            'ù'..='ü' | 'ū' | 'ů' | 'ű' => "u",
            'ý' | 'ÿ' => "y",
            'ź' | 'ż' | 'ž' => "z",
            '’' => "'",
            '⧸' => "/",
            '\u{300}'..='\u{36f}' => "", // accenti separati dalla lettera
            _ => {
                o.push(c);
                continue;
            }
        });
    }
    o
}

/// Chiave per l'ordine alfabetico: i simboli davanti non contano.
pub fn sort_key(s: &str) -> String {
    let f = fold(s);
    let t = f.trim_start_matches(|c: char| !c.is_alphanumeric());
    if t.is_empty() { f } else { t.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(stem: &str, title: &str, artist: &str) -> (String, String) {
        let o = |s: &str| (!s.is_empty()).then(|| s.to_string());
        resolve(stem, &Tags { title: o(title), artist: o(artist) })
    }
    fn p(a: &str, t: &str) -> (String, String) {
        (a.into(), t.into())
    }

    #[test]
    fn autore_nel_nome_del_file() {
        assert_eq!(r("Geoxor - Nana", "", ""), p("Geoxor", "Nana"));
        assert_eq!(r("Skrillex - Fire Away (Virtual Riot Remix)", "Skrillex - Fire Away (Virtual Riot Remix)", "Virtual Riot"), p("Skrillex", "Fire Away (Virtual Riot Remix)"));
        assert_eq!(r("[Electro] - I.Y.F.F.E - Jurassic", "", ""), p("I.Y.F.F.E", "Jurassic"));
        assert_eq!(r("01 - Geoxor - Nana", "", ""), p("Geoxor", "Nana"));
        assert_eq!(r("DrIce - 11-08-2026_3", "", ""), p("DrIce", "11-08-2026_3"));
    }

    #[test]
    fn autore_nei_dettagli() {
        assert_eq!(r("GOAT", "GOAT", "Virtual Riot"), p("Virtual Riot", "GOAT"));
        assert_eq!(r("Need ⧸ Get", "Need / Get", "Virtual Riot"), p("Virtual Riot", "Need / Get"));
        assert_eq!(r("S3RL-I Will Pick You Up FEAT TAMIKA", "I Will Pick You Up", "S3RL, Tamika"), p("S3RL, Tamika", "I Will Pick You Up"));
        assert_eq!(r("03 - Nana", "Nana", "Geoxor"), p("Geoxor", "Nana"));
        assert_eq!(r("brano", "", "Geoxor"), p("Geoxor", "brano"));
        assert_eq!(r("wb", "Britney Spears - Work Bitch (Virtual Riot Remix)", "Virtual Riot"), p("Britney Spears", "Work Bitch (Virtual Riot Remix)"));
        assert_eq!(r("Nana - Radio Edit", "Nana - Radio Edit", "Geoxor"), p("Geoxor", "Nana - Radio Edit"));
    }

    #[test]
    fn senza_autore() {
        assert_eq!(r("Ping! 2", "", ""), p("", "Ping! 2"));
        assert_eq!(r("Ping! 2", "Ping! 2", "Unknown Artist"), p("", "Ping! 2"));
    }

    #[test]
    fn chiavi() {
        assert_eq!(fold("N3ÜRØ Inéz"), "n3uro inez");
        assert_eq!(sort_key("\"[Élan]"), "elan]");
        assert_eq!(sort_key("!!!"), "!!!");
    }
}
