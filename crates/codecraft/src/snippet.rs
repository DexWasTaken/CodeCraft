//! Text with places in it for the caret to go to, as language servers write it: `for ${1:x} in $2 {$0}`.

use std::iter::Peekable;
use std::ops::Range;
use std::str::Chars;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Snippet {
    pub text: String,
    /// Where the caret goes, in order, in characters of `text`.
    pub stops: Vec<Range<usize>>,
}

struct Parser<'a> {
    chars: Peekable<Chars<'a>>,
    text: String,
    len: usize,
    stops: Vec<(u32, Range<usize>)>,
}

impl Snippet {
    pub fn parse(source: &str) -> Snippet {
        let mut parser = Parser {
            chars: source.chars().peekable(),
            text: String::new(),
            len: 0,
            stops: Vec::new(),
        };
        parser.read(false);
        let mut stops = parser.stops;
        // `$0` is the last one.
        stops.sort_by_key(|s| (s.0 == 0, s.0));
        // The others with the same number would repeat what is typed in the first.
        stops.dedup_by_key(|s| s.0);
        Snippet {
            text: parser.text,
            stops: stops.into_iter().map(|s| s.1).collect(),
        }
    }
}

impl Parser<'_> {
    fn push(&mut self, c: char) {
        self.text.push(c);
        self.len += 1;
    }

    /// Read up to the end, or to the `}` of the place this is `inside` of.
    fn read(&mut self, inside: bool) {
        while let Some(c) = self.chars.next() {
            match c {
                '}' if inside => return,
                '\\' => {
                    let next = self.chars.next_if(|c| matches!(c, '$' | '}' | '\\' | ',' | '|'));
                    self.push(next.unwrap_or('\\'));
                }
                '$' => self.place(),
                c => self.push(c),
            }
        }
    }

    fn word(&mut self) -> String {
        std::iter::from_fn(|| self.chars.next_if(|c| c.is_ascii_alphanumeric() || *c == '_')).collect()
    }

    /// What comes after a `$`: a number, or the name of something we have no value for.
    fn place(&mut self) {
        let start = self.len;
        let braces = self.chars.next_if_eq(&'{').is_some();
        let name = self.word();
        if name.is_empty() {
            self.push('$');
            if braces {
                self.push('{');
            }
            return;
        }
        // Outer places go before the ones inside them.
        let at = self.stops.len();
        let number = name.parse().ok();
        if let Some(number) = number {
            self.stops.push((number, start..start));
        }
        if braces {
            match self.chars.next() {
                Some(':') => self.read(true),
                Some('|') => self.choice(),
                Some('}') | None => {}
                Some(_) => while self.chars.next().is_some_and(|c| c != '}') {},
            }
        }
        if number.is_some() {
            self.stops[at].1.end = self.len;
        }
    }

    /// The first of `a,b|}`.
    fn choice(&mut self) {
        let mut first = true;
        while let Some(c) = self.chars.next() {
            match c {
                '|' => {
                    self.chars.next_if_eq(&'}');
                    return;
                }
                ',' => first = false,
                c if first => self.push(c),
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(source: &str) -> (String, Vec<Range<usize>>) {
        let s = Snippet::parse(source);
        (s.text, s.stops)
    }

    #[test]
    fn places_come_in_order_with_the_end_last() {
        assert_eq!(parsed("é($1)$0"), ("é()".into(), vec![2..2, 3..3]));
        assert_eq!(
            parsed("for ${2:x} in ${1:all} { $0 } $2"),
            ("for x in all {  }".to_owned() + " ", vec![9..12, 4..5, 15..15])
        );
    }

    #[test]
    fn odd_parts_become_text() {
        assert_eq!(parsed(r"\$a \} \\ $ ${"), (r"$a } \ $ ${".into(), vec![]));
        assert_eq!(parsed("${1|on,off|} ${TM_NAME:x}$TM_OTHER$0"), ("on x".into(), vec![0..2, 4..4]));
        assert_eq!(parsed("${1:a${2:b}}"), ("ab".into(), vec![0..2, 1..2]));
    }
}
