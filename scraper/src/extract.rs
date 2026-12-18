//! Text parsing shared by all sources: years of experience and pay ranges.

use regex::Regex;
use std::sync::LazyLock;

/// "5+ years", "5 plus years", "3-5 years", "3 to 5 years", "10 or more years", "2 yrs".
static YEARS_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b(\d{1,2})\s*(?:\+|plus\b|(?:-|–|to)\s*\d{1,2}\s*\+?)?\s*(?:or more\s+)?(?:years?|yrs?)\b",
    )
    .unwrap()
});

/// "$216,200 and $394,000", "$22.50 - $35.00", "$120,000 to $180,000".
static RANGE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\$\s?([\d,]+(?:\.\d+)?)\s*(?:and|to|-|–|—)\s*\$\s?([\d,]+(?:\.\d+)?)").unwrap()
});

static SINGLE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\$\s?([\d,]+(?:\.\d+)?)").unwrap());

static ENTITY_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"&(#?[A-Za-z0-9]{1,8});").unwrap());

static TAG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]*>").unwrap());

/// Highest "N years" figure in the text (a posting asking for "5+ years of X and
/// 3+ years of Y" needs 5). The lower bound of a range counts ("3-5 years" -> 3).
pub fn years_of_experience(text: &str) -> Option<i32> {
    YEARS_RE
        .captures_iter(text)
        .filter_map(|c| c[1].parse::<i32>().ok())
        .filter(|&n| n > 0 && n <= 40)
        .max()
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Compensation {
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub currency: Option<String>,
    /// The sentence the figures came from, for anything the parser misses.
    pub text: Option<String>,
}

pub fn compensation(html: &str) -> Compensation {
    let text = strip_html(html);
    let num = |s: &str| s.replace(',', "").parse::<f64>().ok();

    if let Some(c) = RANGE_RE.captures(&text) {
        return Compensation {
            min: num(&c[1]),
            max: num(&c[2]),
            currency: Some("USD".into()),
            text: Some(sentence_around(&text, c.get(0).unwrap().start())),
        };
    }
    if let Some(c) = SINGLE_RE.captures(&text) {
        let v = num(&c[1]);
        return Compensation {
            min: v,
            max: v,
            currency: Some("USD".into()),
            text: Some(sentence_around(&text, c.get(0).unwrap().start())),
        };
    }
    Compensation::default()
}

pub fn strip_html(html: &str) -> String {
    let text = html.replace("<br>", "\n").replace("<br/>", "\n").replace("<br />", "\n");
    TAG_RE.replace_all(&text, "").trim().to_string()
}

/// Decodes the HTML entities job boards use. Greenhouse escapes its HTML once
/// more, so call this twice there.
pub fn decode_entities(text: &str) -> String {
    ENTITY_RE
        .replace_all(text, |c: &regex::Captures| {
            let named = match &c[1] {
                "amp" => "&",
                "lt" => "<",
                "gt" => ">",
                "quot" => "\"",
                "apos" => "'",
                "nbsp" => " ",
                "mdash" => "—",
                "ndash" => "–",
                "rsquo" | "lsquo" => "'",
                "ldquo" | "rdquo" => "\"",
                "hellip" => "…",
                "bull" => "•",
                n if n.starts_with('#') => {
                    let code = match n.strip_prefix("#x").or_else(|| n.strip_prefix("#X")) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok(),
                        None => n[1..].parse().ok(),
                    };
                    return code.and_then(char::from_u32).map(String::from).unwrap_or_default();
                }
                _ => return c[0].to_string(),
            };
            named.to_string()
        })
        .into_owned()
}

/// HTML to plain text, one paragraph or list item per line.
pub fn html_lines(html: &str) -> String {
    let html = ["<p", "<div", "<li", "<ul"]
        .iter()
        .fold(html.to_string(), |h, tag| h.replace(tag, &format!("\n{tag}")));
    // Non-breaking spaces (raw or &nbsp;) would hide headings from `requirements`.
    let plain = decode_entities(&strip_html(&html)).replace('\u{a0}', " ");
    plain.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n")
}

/// Unix seconds to "YYYY-MM-DDTHH:MM:SSZ" (days-to-civil, Howard Hinnant's method).
pub fn rfc3339(ts: i64) -> String {
    let (days, secs) = (ts.div_euclid(86_400), ts.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", secs / 3600, secs % 3600 / 60, secs % 60)
}

fn sentence_around(text: &str, pos: usize) -> String {
    let start = text[..pos]
        .rfind(|c| c == '.' || c == '\n')
        .map(|i| i + 1)
        .unwrap_or(0);
    let end = text[pos..]
        .find(|c| c == '\n')
        .map(|i| pos + i)
        .unwrap_or(text.len());
    // Extend to the end of the sentence, skipping the decimal points in "$22.50".
    let end = text[pos..end]
        .match_indices(". ")
        .map(|(i, _)| pos + i + 1)
        .next()
        .unwrap_or(end);
    text[start..end].trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entities() {
        assert_eq!(decode_entities("$1 &amp;mdash; $2"), "$1 &mdash; $2");
        assert_eq!(decode_entities("$1 &mdash; $2 &#39;x&#x27; &bogus;"), "$1 — $2 'x' &bogus;");
    }

    #[test]
    fn years() {
        assert_eq!(years_of_experience("15+ years of experience in ML"), Some(15));
        assert_eq!(years_of_experience("3-5 years in sales; 2+ years retail"), Some(3));
        assert_eq!(years_of_experience("10 or more years"), Some(10));
        assert_eq!(years_of_experience("5 plus years of kernel work"), Some(5));
        assert_eq!(years_of_experience("No experience needed"), None);
    }

    #[test]
    fn pay() {
        let c = compensation(
            "Range. The base pay range for this role is between $216,200 and $394,000, and your base pay will depend on location.<br><br>More",
        );
        assert_eq!(c.min, Some(216_200.0));
        assert_eq!(c.max, Some(394_000.0));
        assert!(c.text.unwrap().starts_with("The base pay range"));
        assert_eq!(compensation("Your base pay will depend on skills.").min, None);
    }
}
