//! Title normalization: `title_key` for matching and `title_id` for identity.

/// Normalized title for matching: lowercase, no punctuation, no leading
/// "the", single spaces. Apostrophes are dropped without leaving a gap
/// ("Schindler's" becomes "schindlers"); other punctuation becomes a space.
/// `&` becomes "and", so "Law & Order" and "Law and Order" match.
pub fn title_key(title: &str) -> String {
    let mut cleaned = String::with_capacity(title.len());
    for c in title.chars() {
        match c {
            '\'' | '\u{2019}' | '`' => {}
            '&' => cleaned.push_str(" and "),
            c if c.is_alphanumeric() => cleaned.extend(c.to_lowercase()),
            _ => cleaned.push(' '),
        }
    }
    let words: Vec<&str> = cleaned.split_whitespace().collect();
    let words = match words.as_slice() {
        ["the", rest @ ..] if !rest.is_empty() => rest,
        all => all,
    };
    words.join(" ")
}

/// Stable identity of a movie: `m-<key>-<year>`, with `0` for no year.
pub fn movie_id(title_key: &str, year: Option<i32>) -> String {
    format!("m-{}-{}", title_key.replace(' ', "-"), year.unwrap_or(0))
}

/// Stable identity of a show: `s-<key>`.
pub fn show_id(title_key: &str) -> String {
    format!("s-{}", title_key.replace(' ', "-"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys() {
        assert_eq!(title_key("The Matrix"), "matrix");
        assert_eq!(title_key("Schindler's List"), "schindlers list");
        assert_eq!(title_key("Law & Order: SVU"), "law and order svu");
        assert_eq!(title_key("  Mr.  Robot "), "mr robot");
        assert_eq!(title_key("Amélie"), "amélie");
        assert_eq!(title_key("WALL·E"), "wall e");
        // A title that is only "The" keeps it.
        assert_eq!(title_key("The"), "the");
        // "the" in the middle stays.
        assert_eq!(title_key("Into the Wild"), "into the wild");
    }

    #[test]
    fn ids() {
        assert_eq!(movie_id("dune", Some(1984)), "m-dune-1984");
        assert_eq!(movie_id("dune", Some(2021)), "m-dune-2021");
        assert_eq!(movie_id("some film", None), "m-some-film-0");
        assert_eq!(show_id("breaking bad"), "s-breaking-bad");
    }
}
