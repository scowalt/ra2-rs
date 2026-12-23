//! Zone and trigger names from the original AI scripts. The scripts are only
//! tokenized, never executed. Anything unusual yields no triggers, not an error.
use std::{collections::BTreeMap, path::Path};

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Text(String),
    Word(String),
    Mark(char),
}
fn tokens(source: &str) -> Vec<Token> {
    let mut out = vec![];
    let mut rest = source;
    while let Some(c) = rest.chars().next() {
        if c == '#' {
            rest = rest.find('\n').map_or("", |end| &rest[end..]);
        } else if c == '"' || c == '\'' {
            let long = [c, c, c].iter().collect::<String>();
            if let Some(body) = rest.strip_prefix(long.as_str()) {
                rest = body
                    .find(long.as_str())
                    .map_or("", |end| &body[end + long.len()..]);
                continue;
            }
            let body = &rest[1..];
            let mut text = String::new();
            let mut used = body.len();
            let mut escaped = false;
            for (i, v) in body.char_indices() {
                if v == '\n' || (v == c && !escaped) {
                    used = i + 1;
                    break;
                }
                escaped = v == '\\' && !escaped;
                if !escaped {
                    text.push(v);
                }
            }
            out.push(Token::Text(text));
            rest = &body[used..];
        } else if c.is_alphanumeric() || c == '_' {
            let end = rest
                .find(|v: char| !v.is_alphanumeric() && v != '_')
                .unwrap_or(rest.len());
            out.push(Token::Word(rest[..end].into()));
            rest = &rest[end..];
        } else {
            if !c.is_whitespace() {
                out.push(Token::Mark(c));
            }
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}
fn word(t: Option<&Token>, text: &str) -> bool {
    matches!(t, Some(Token::Word(w)) if w == text)
}
fn mark(t: Option<&Token>, c: char) -> bool {
    t == Some(&Token::Mark(c))
}
fn text(t: Option<&Token>) -> Option<&String> {
    match t {
        Some(Token::Text(s)) => Some(s),
        _ => None,
    }
}
/// `"Fire"`, `["Left", "Right"]` or `("Left", "Right")`.
fn texts(value: &[Token]) -> Option<Vec<String>> {
    if let Some(s) = text(value.first()) {
        return Some(vec![s.clone()]);
    }
    (mark(value.first(), '[') || mark(value.first(), '(')).then(|| {
        value[1..]
            .iter()
            .take_while(|t| matches!(t, Token::Text(_) | Token::Mark(',')))
            .filter_map(|t| text(Some(t)).cloned())
            .collect()
    })
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Zone {
    name: Option<String>,
    triggers: Option<Vec<String>>,
}
fn class_defaults(source: &str, out: &mut BTreeMap<String, Zone>) {
    let tokens = tokens(source);
    let mut current: Option<String> = None;
    for i in 0..tokens.len() {
        let at = |n: usize| tokens.get(i + n);
        if word(at(0), "class")
            && let Some(Token::Word(name)) = at(1)
        {
            current = Some(name.clone());
            out.entry(name.clone()).or_default();
        }
        let Some(class) = &current else {
            continue;
        };
        if word(at(0), "self")
            && mark(at(1), '.')
            && mark(at(3), '=')
            && let Some(Token::Word(field)) = at(2)
        {
            // The first literal is the constructor's default.
            let zone = out.get_mut(class).unwrap();
            match field.as_str() {
                "zone" if zone.name.is_none() => zone.name = text(at(4)).cloned(),
                "trigger" | "triggers" if zone.triggers.is_none() => {
                    zone.triggers = texts(&tokens[i + 4..])
                }
                _ => (),
            }
        }
    }
}
/// `list.append( ("Robot", "Class", { 'zone': "...", 'triggers': [...] }) )`
fn robots(source: &str) -> BTreeMap<String, (String, Zone)> {
    let tokens = tokens(source);
    let mut out = BTreeMap::new();
    for i in 0..tokens.len() {
        if !word(tokens.get(i), "append") {
            continue;
        }
        let end = tokens[i + 1..]
            .iter()
            .position(|t| word(Some(t), "append"))
            .map_or(tokens.len(), |n| i + 1 + n);
        let call = &tokens[i + 1..end];
        if !mark(call.first(), '(') || !mark(call.get(1), '(') || !mark(call.get(3), ',') {
            continue;
        }
        let (Some(robot), Some(class)) = (text(call.get(2)), text(call.get(4))) else {
            continue;
        };
        let mut zone = Zone::default();
        for n in 5..call.len() {
            if !mark(call.get(n + 1), ':') {
                continue;
            }
            match text(call.get(n)).map(String::as_str) {
                Some("zone") => zone.name = text(call.get(n + 2)).cloned(),
                Some("trigger" | "triggers") => zone.triggers = texts(&call[n + 2..]),
                _ => (),
            }
        }
        out.insert(robot.to_lowercase(), (class.clone(), zone));
    }
    out
}

/// What the original computer players do with a named SmartZone.
#[derive(Clone, Debug, Default)]
pub struct ZoneTriggers {
    classes: BTreeMap<String, Zone>,
    robots: BTreeMap<String, (String, Zone)>,
}
impl ZoneTriggers {
    pub fn load(root: &Path) -> Self {
        let mut bindings = String::new();
        let mut classes = vec![];
        for entry in std::fs::read_dir(root.join("AI"))
            .into_iter()
            .flatten()
            .flatten()
        {
            let path = entry.path();
            if !path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("py"))
            {
                continue;
            }
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            let source = String::from_utf8_lossy(&bytes).into_owned();
            if path
                .file_stem()
                .is_some_and(|n| n.eq_ignore_ascii_case("bindings"))
            {
                bindings = source;
            } else {
                classes.push(source);
            }
        }
        Self::parse(&bindings, classes.iter().map(String::as_str))
    }
    pub fn parse<'a>(bindings: &str, classes: impl IntoIterator<Item = &'a str>) -> Self {
        let mut result = Self {
            robots: robots(bindings),
            ..Default::default()
        };
        for source in classes {
            class_defaults(source, &mut result.classes);
        }
        result
    }
    /// Controls pressed while an opponent is in `zone` of `robot`. The robot's own
    /// entry decides when it uses this zone. Other robots get what the classes
    /// with this default zone press; most classes agree on one list.
    pub fn triggers(&self, robot: &str, zone: &str) -> Vec<String> {
        let zone = zone.trim();
        let same = |z: &Zone| {
            z.name
                .as_ref()
                .is_some_and(|n| n.trim().eq_ignore_ascii_case(zone))
        };
        if let Some((class, own)) = self.robots.get(&robot.trim().to_lowercase()) {
            let default = self.classes.get(class).cloned().unwrap_or_default();
            let used = Zone {
                name: own.name.clone().or(default.name),
                triggers: own.triggers.clone().or(default.triggers),
            };
            if same(&used) {
                return used.triggers.unwrap_or_default();
            }
        }
        let lists: Vec<_> = self
            .classes
            .values()
            .filter(|z| same(z))
            .filter_map(|z| z.triggers.as_ref())
            .collect();
        lists
            .iter()
            .rev()
            .max_by_key(|a| lists.iter().filter(|b| b == a).count())
            .map_or_else(Vec::new, |t| t.to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // Written for this test in the shape of the original scripts.
    const CLASSES: &str = r#"
class Striker(AI.SuperAI):
    "Hits things. self.zone = 'docstring'"
    name = "Striker"
    def __init__(self, **args):
        # self.zone = "comment"
        self.zone = "weapon"   # trailing 'quote
        self.triggers = ["Fire"]
        if 'triggers' in args: self.triggers = args['triggers']
    def Tick(self):
        self.zone = "later"
class Lifter(AI.SuperAI):
    def __init__(self, **args):
        self.zone = "flip"
        self.trigger = "Flip"
class Turner(AI.SuperAI):
    def __init__(self, **args):
        self.zone = "whipzone"
        if 'zone' in args: self.zone = args['zone']
"#;
    const BINDINGS: &str = r#"
def load(list):
    # list.append( ("Paws", "Lifter", {}) )
    list.append( ("Paws", "Striker", { 'radius':1.4, 'triggers': ['LeftPaw', "RightPaw"], 'weapons': (13, 14) }) )
    list.append( ("Spin's Arm", "Turner", { 'zone': "swing", 'nose' : -math.pi / 2 }) )
    list.append( ("Plain", "Striker", {}) )
    list.append( ("Odd", "NoSuchClass", {
        'zone': "weapon" }) )
    list.append( ("Single", "Lifter", { 'trigger': 'Up' }) )
"#;
    #[test]
    fn robot_entries_override_class_defaults_and_comments_are_ignored() {
        let z = ZoneTriggers::parse(BINDINGS, [CLASSES]);
        assert_eq!(z.triggers("PAWS", "Weapon"), ["LeftPaw", "RightPaw"]);
        assert_eq!(z.triggers("Plain", "weapon"), ["Fire"]);
        assert_eq!(z.triggers("Single", "flip"), ["Up"]);
        // This class turns the whole robot; it presses nothing for its zone.
        assert!(z.triggers("Spin's Arm", "swing").is_empty());
        assert!(z.triggers("Someone", "whipzone").is_empty());
        assert!(z.triggers("Odd", "weapon").is_empty());
        // A robot without an entry, or with another zone, uses the class defaults.
        assert_eq!(z.triggers("Someone", " weapon "), ["Fire"]);
        assert_eq!(z.triggers("Plain", "flip"), ["Flip"]);
        assert!(z.triggers("Someone", "later").is_empty());
        assert!(z.triggers("Someone", "").is_empty());
    }
    #[test]
    fn odd_or_missing_scripts_give_no_triggers() {
        for (bindings, class) in [
            ("", ""),
            ("list.append(", "class"),
            ("list.append( (\"A", "class A(:\n self.zone ="),
            ("list.append((\"A\",\"B\",{'triggers':", "self.zone = 'x'"),
            ("\"\"\"never closed", "class A:\n self.triggers = ["),
        ] {
            assert!(
                ZoneTriggers::parse(bindings, [class])
                    .triggers("A", "weapon")
                    .is_empty()
            );
        }
        let none = ZoneTriggers::load(Path::new("/nonexistent"));
        assert!(none.triggers("Scout", "flip").is_empty());
    }
    #[test]
    fn unlisted_robots_follow_the_majority_of_classes() {
        let class = |name: &str, trigger: &str| {
            format!("class {name}:\n self.zone = 'weapon'\n self.triggers = ['{trigger}']\n")
        };
        let sources = [
            class("A", "Srimech"),
            class("B", "Fire"),
            class("C", "Fire"),
        ];
        let z = ZoneTriggers::parse("", sources.iter().map(String::as_str));
        assert_eq!(z.triggers("Mine", "weapon"), ["Fire"]);
    }
}
