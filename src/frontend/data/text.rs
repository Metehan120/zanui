/// The UI renders text, never HTML. Preserve paragraph boundaries and decode
/// common/numeric entities without pulling an HTML renderer into the app.
pub fn plain_text(html: &str) -> String {
    let mut text = String::new();
    let mut characters = html.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '<' => {
                let tag: String = characters.by_ref().take_while(|&c| c != '>').collect();
                let tag = tag.trim();
                if tag
                    .get(..2)
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case("br"))
                    || ["/p", "/div", "/li"]
                        .iter()
                        .any(|closing| tag.eq_ignore_ascii_case(closing))
                {
                    text.push('\n');
                }
            }
            '&' => {
                let mut entity = String::new();
                while let Some(&next) = characters.peek() {
                    if next == ';' || next.is_whitespace() || entity.len() >= 16 {
                        break;
                    }
                    entity.push(characters.next().unwrap());
                }
                if characters.peek() == Some(&';') {
                    characters.next();
                    let decoded = match entity.as_str() {
                        "amp" => Some('&'),
                        "lt" => Some('<'),
                        "gt" => Some('>'),
                        "quot" => Some('"'),
                        "apos" | "#39" => Some('\''),
                        "nbsp" => Some(' '),
                        "mdash" => Some('—'),
                        "ndash" => Some('–'),
                        _ => entity
                            .strip_prefix("#x")
                            .or_else(|| entity.strip_prefix("#X"))
                            .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                            .or_else(|| {
                                entity
                                    .strip_prefix('#')
                                    .and_then(|number| number.parse().ok())
                            })
                            .and_then(char::from_u32),
                    };
                    if let Some(decoded) = decoded {
                        text.push(decoded);
                    } else {
                        text.push('&');
                        text.push_str(&entity);
                        text.push(';');
                    }
                } else {
                    text.push('&');
                    text.push_str(&entity);
                }
            }
            _ => text.push(character),
        }
    }
    let mut result = String::new();
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        if !result.is_empty() {
            result.push_str("\n\n");
        }
        result.push_str(line);
    }
    result
}
