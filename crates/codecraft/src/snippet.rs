//! Text with places in it for the caret to go to, as language servers write it: `for ${1:x} in $2 {$0}`.

use std::collections::HashMap;
use std::iter::Peekable;
use std::ops::Range;
use std::str::Chars;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Snippet {
    pub text: String,
    /// Where the caret goes, in order, in characters of `text`. A place that is used more than once has each
    /// of its copies there, the first one first, so that what is typed goes into all of them.
    pub stops: Vec<Vec<Range<usize>>>,
}

/// The value of a variable such as `TM_FILENAME`, by its name.
pub type Values<'a> = &'a dyn Fn(&str) -> Option<String>;

struct Parser<'a> {
    chars: Peekable<Chars<'a>>,
    values: Values<'a>,
    text: String,
    len: usize,
    stops: Vec<(u32, Range<usize>)>,
    /// The text of each numbered place, for copies of it without text of their own.
    texts: HashMap<u32, String>,
}

impl Snippet {
    pub fn parse(source: &str) -> Snippet {
        Snippet::parse_with(source, &|_| None)
    }

    /// The same, with `values` for the variables. One without a value becomes its default text.
    pub fn parse_with(source: &str, values: Values<'_>) -> Snippet {
        let mut parser = Parser {
            chars: source.chars().peekable(),
            values,
            text: String::new(),
            len: 0,
            stops: Vec::new(),
            texts: HashMap::new(),
        };
        parser.read(false);
        let mut stops = parser.stops;
        // `$0` is the last one. The sort keeps copies in the order they are in.
        stops.sort_by_key(|s| (s.0 == 0, s.0));
        let mut grouped: Vec<(u32, Vec<Range<usize>>)> = Vec::new();
        for (number, range) in stops {
            match grouped.last_mut() {
                Some((n, ranges)) if *n == number => ranges.push(range),
                _ => grouped.push((number, vec![range])),
            }
        }
        Snippet {
            text: parser.text,
            stops: grouped.into_iter().map(|g| g.1).collect(),
        }
    }

    /// Where each place starts, without its copies.
    #[cfg(test)]
    fn firsts(&self) -> Vec<Range<usize>> {
        self.stops.iter().filter_map(|copies| copies.first().cloned()).collect()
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
        let value = if number.is_none() { (self.values)(&name) } else { None };
        // What the default text would add, to take back when there is a value.
        let before = (self.text.len(), self.len, self.stops.len());
        let texts = value.as_ref().map(|_| self.texts.clone());
        if braces {
            match self.chars.next() {
                Some(':') => self.read(true),
                Some('|') => self.choice(),
                Some('}') | None => {}
                Some(_) => while self.chars.next().is_some_and(|c| c != '}') {},
            }
        }
        if let Some(number) = number {
            self.copy(number, start);
            self.stops[at].1.end = self.len;
        }
        if let Some(value) = value {
            self.text.truncate(before.0);
            self.len = before.1;
            self.stops.truncate(before.2);
            self.texts = texts.unwrap_or_default();
            value.chars().for_each(|c| self.push(c));
        }
    }

    /// A place from `start` on without text gets that of the place it copies; one with text is what later ones copy.
    fn copy(&mut self, number: u32, start: usize) {
        if self.len == start {
            if let Some(text) = self.texts.get(&number).cloned() {
                text.chars().for_each(|c| self.push(c));
            }
        } else {
            let text = self.text.chars().skip(start).collect();
            self.texts.entry(number).or_insert(text);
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
        let firsts = s.firsts();
        (s.text, firsts)
    }

    #[test]
    fn places_come_in_order_with_the_end_last() {
        assert_eq!(parsed("é($1)$0"), ("é()".into(), vec![2..2, 3..3]));
        assert_eq!(
            parsed("for ${2:x} in ${1:all} { $0 } $2"),
            ("for x in all {  } x".to_owned(), vec![9..12, 4..5, 15..15])
        );
    }

    #[test]
    fn a_place_used_again_starts_with_the_same_text_and_is_typed_in_together() {
        let s = Snippet::parse("for ${1:i} := 0; $1 < ${2:n}; $1++ {$0}");
        assert_eq!(s.text, "for i := 0; i < n; i++ {}");
        let copies: Vec<usize> = s.stops.iter().map(Vec::len).collect();
        assert_eq!(copies, [3, 1, 1]);
        assert_eq!(s.stops.first().map(|c| c.iter().map(|r| r.start).collect::<Vec<_>>()), Some(vec![4, 12, 19]));
    }

    #[test]
    fn odd_parts_become_text() {
        assert_eq!(parsed(r"\$a \} \\ $ ${"), (r"$a } \ $ ${".into(), vec![]));
        assert_eq!(parsed("${1|on,off|} ${TM_NAME:x}$TM_OTHER$0"), ("on x".into(), vec![0..2, 4..4]));
        assert_eq!(parsed("${1:a${2:b}}"), ("ab".into(), vec![0..2, 1..2]));
    }

    #[test]
    fn variables_with_a_value_take_the_place_of_their_default() {
        let values = |name: &str| (name == "TM_FILENAME").then(|| "main.go".to_owned());
        let s = Snippet::parse_with("// $TM_FILENAME ${TM_FILENAME:x${1:y}} ${OTHER:z}$1", &values);
        assert_eq!(s.text, "// main.go main.go z");
        assert_eq!(s.firsts().first(), Some(&(20..20)));
        assert_eq!(s.stops.len(), 1);
    }
}
