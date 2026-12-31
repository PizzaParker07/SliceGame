//! `data get entity` yanıtındaki metin NBT'yi (SNBT) okur.

use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// Bizim baktığımız alanlarda `f64` yeterli; büyük `long` değerler yuvarlanabilir.
    Number(f64),
    Text(String),
    List(Vec<Value>),
    Map(BTreeMap<String, Value>),
}

impl Value {
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Map(map) => map.get(key),
            _ => None,
        }
    }

    pub fn number(&self) -> Option<f64> {
        match self {
            Value::Number(n) => Some(*n),
            _ => None,
        }
    }

    /// Tam ve aralığa sığan sayı. Sığmayan değer bilinmiyor sayılır.
    pub fn int(&self) -> Option<i32> {
        let n = self.number()?;
        (n.fract() == 0.0 && (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&n))
            .then_some(n as i32)
    }

    pub fn text(&self) -> Option<&str> {
        match self {
            Value::Text(text) => Some(text),
            _ => None,
        }
    }

    pub fn list(&self) -> Option<&[Value]> {
        match self {
            Value::List(list) => Some(list),
            _ => None,
        }
    }
}

/// Metnin tamamı tek bir değer değilse `None`.
pub fn parse(text: &str) -> Option<Value> {
    let mut reader = Reader { text, at: 0 };
    let value = reader.value(0)?;
    reader.space();
    (reader.at == text.len()).then_some(value)
}

/// Bileşiğin alanları, değerleri oyunun yazdığı gibi: başka bir komuta aynen yazılabilsin.
pub fn fields(text: &str) -> Option<Vec<(String, &str)>> {
    let mut reader = Reader { text, at: 0 };
    let mut found = Vec::new();
    if !reader.eat('{') {
        return None;
    }
    if !reader.eat('}') {
        loop {
            reader.space();
            let start = reader.at;
            let quoted = matches!(reader.peek()?, '"' | '\'');
            if quoted {
                reader.quoted()?;
            } else {
                reader.bare()?;
            }
            let key = text[start..reader.at].to_owned();
            if !reader.eat(':') {
                return None;
            }
            reader.space();
            let start = reader.at;
            reader.value(1)?;
            found.push((key, &text[start..reader.at]));
            if reader.eat('}') {
                break;
            }
            if !reader.eat(',') {
                return None;
            }
        }
    }
    reader.space();
    (reader.at == text.len()).then_some(found)
}

/// İç içe geçme sınırı; kötü niyetli bir eşya yığını taşırmasın.
const DEPTH: u32 = 128;

struct Reader<'a> {
    text: &'a str,
    at: usize,
}

impl Reader<'_> {
    fn peek(&self) -> Option<char> {
        self.text[self.at..].chars().next()
    }

    fn next(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.at += c.len_utf8();
        Some(c)
    }

    fn space(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.next();
        }
    }

    fn eat(&mut self, wanted: char) -> bool {
        self.space();
        let found = self.peek() == Some(wanted);
        if found {
            self.next();
        }
        found
    }

    fn value(&mut self, depth: u32) -> Option<Value> {
        if depth > DEPTH {
            return None;
        }
        self.space();
        match self.peek()? {
            '{' => self.map(depth),
            '[' => self.list(depth),
            '"' | '\'' => self.quoted().map(Value::Text),
            _ => self.bare().map(|word| match number(word) {
                Some(n) => Value::Number(n),
                None => Value::Text(word.to_owned()),
            }),
        }
    }

    fn map(&mut self, depth: u32) -> Option<Value> {
        self.next();
        let mut map = BTreeMap::new();
        if self.eat('}') {
            return Some(Value::Map(map));
        }
        loop {
            self.space();
            let key = match self.peek()? {
                '"' | '\'' => self.quoted()?,
                _ => self.bare()?.to_owned(),
            };
            if !self.eat(':') {
                return None;
            }
            map.insert(key, self.value(depth + 1)?);
            if self.eat('}') {
                return Some(Value::Map(map));
            }
            if !self.eat(',') {
                return None;
            }
        }
    }

    fn list(&mut self, depth: u32) -> Option<Value> {
        self.next();
        self.space();
        // `[I; 1, 2]` gibi sayı dizileri
        let rest = &self.text.as_bytes()[self.at..];
        if matches!(rest, [b'B' | b'I' | b'L', b';', ..]) {
            self.at += 2;
        }
        let mut list = Vec::new();
        if self.eat(']') {
            return Some(Value::List(list));
        }
        loop {
            list.push(self.value(depth + 1)?);
            if self.eat(']') {
                return Some(Value::List(list));
            }
            if !self.eat(',') {
                return None;
            }
        }
    }

    fn quoted(&mut self) -> Option<String> {
        let quote = self.next()?;
        let mut out = String::new();
        loop {
            match self.next()? {
                c if c == quote => return Some(out),
                '\\' => match self.next()? {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    'r' => out.push('\r'),
                    c => out.push(c),
                },
                c => out.push(c),
            }
        }
    }

    fn bare(&mut self) -> Option<&str> {
        let start = self.at;
        while self
            .peek()
            .is_some_and(|c| c.is_ascii_alphanumeric() || "_-.+".contains(c))
        {
            self.next();
        }
        (self.at > start).then(|| &self.text[start..self.at])
    }
}

fn number(word: &str) -> Option<f64> {
    match word {
        "true" => return Some(1.0),
        "false" => return Some(0.0),
        _ => {}
    }
    // `NaN` ve `Infinity` sayı sayılmaz.
    if !word
        .trim_start_matches(['-', '+', '.'])
        .starts_with(|c: char| c.is_ascii_digit())
    {
        return None;
    }
    let digits = word
        .strip_suffix(['b', 'B', 's', 'S', 'l', 'L', 'f', 'F', 'd', 'D'])
        .unwrap_or(word);
    digits.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_every_kind_of_value() {
        let v = parse(
            r#"{Pos: [1.5d, -64.0d, 1.0E-4d], UUID: [I; -1, 2], Health: 20.0f, "minecraft:x": 1b,
               id: "minecraft:stone", name: '{"text":"a\'b"}', big: 9223372036854775807L, e: {}, l: []}"#,
        )
        .unwrap();
        let pos: Vec<_> = v
            .get("Pos")
            .unwrap()
            .list()
            .unwrap()
            .iter()
            .map(|p| p.number())
            .collect();
        assert_eq!(pos, [Some(1.5), Some(-64.0), Some(0.0001)]);
        assert_eq!(v.get("UUID").unwrap().list().unwrap()[0].int(), Some(-1));
        assert_eq!(v.get("Health").unwrap().number(), Some(20.0));
        assert_eq!(v.get("minecraft:x").unwrap().int(), Some(1));
        assert_eq!(v.get("id").unwrap().text(), Some("minecraft:stone"));
        assert_eq!(v.get("name").unwrap().text(), Some(r#"{"text":"a'b"}"#));
        assert_eq!(v.get("big").unwrap().int(), None);
    }

    #[test]
    fn broken_text_is_none() {
        for bad in [
            "",
            "{",
            "{a}",
            "{a:1",
            "[1,",
            "\"x",
            "{a:1} x",
            "[1 2]",
            "{a:<...>}",
        ] {
            assert_eq!(parse(bad), None, "{bad}");
        }
        assert_eq!(parse(&"[".repeat(100_000)), None);
        assert_eq!(parse("NaNf").unwrap().number(), None);
    }
}
