//! What the original AI scripts say about each robot: the controls that they press for a
//! SmartZone, and what they do while the robot is upside down. The scripts are only
//! tokenized, never executed. Anything unusual yields nothing, not an error.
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
struct Script {
    zone: Option<String>,
    triggers: Option<Vec<String>>,
    own_invert_handler: bool,
    invertible: bool,
}
fn class_defaults(source: &str, out: &mut BTreeMap<String, Script>) {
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
        if word(at(0), "def") && word(at(1), "InvertHandler") {
            out.get_mut(class).unwrap().own_invert_handler = true;
        }
        if word(at(0), "self")
            && mark(at(1), '.')
            && mark(at(3), '=')
            && let Some(Token::Word(field)) = at(2)
        {
            // The first literal is the constructor's default.
            let script = out.get_mut(class).unwrap();
            match field.as_str() {
                "zone" if script.zone.is_none() => script.zone = text(at(4)).cloned(),
                "trigger" | "triggers" if script.triggers.is_none() => {
                    script.triggers = texts(&tokens[i + 4..])
                }
                _ => (),
            }
        }
    }
}
/// `createAIForRobot` uses the first exact name in Bindings.py, even if its class is missing.
fn robots(source: &str, classes: &BTreeMap<String, Script>) -> BTreeMap<String, Option<Script>> {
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
        let std::collections::btree_map::Entry::Vacant(entry) = out.entry(robot.clone()) else {
            continue;
        };
        let Some(mut script) = classes.get(class).cloned() else {
            entry.insert(None);
            continue;
        };
        for n in 5..call.len() {
            if !mark(call.get(n + 1), ':') {
                continue;
            }
            match text(call.get(n)).map(String::as_str) {
                Some("zone") => script.zone = text(call.get(n + 2)).cloned().or(script.zone),
                Some("trigger" | "triggers") => {
                    script.triggers = texts(&call[n + 2..]).or(script.triggers)
                }
                Some("invertible") => script.invertible = word(call.get(n + 2), "True"),
                _ => (),
            }
        }
        entry.insert(Some(script));
    }
    out
}

/// What a computer player of the original does while its robot is upside down.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Overturned<Control = String> {
    /// `'invertible': True`: it fights on, with throttle and turn reversed.
    FightsOn,
    /// The common `InvertHandler`: it drives in eight directions, one after the other.
    DrivesAbout,
    /// Its class's own `InvertHandler`: it presses these controls once a second.
    Strikes(Vec<Control>),
}

/// What the original computer players do, by the name of the robot.
#[derive(Clone, Debug, Default)]
pub struct AiScripts {
    robots: BTreeMap<String, Option<Script>>,
}
impl AiScripts {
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
        let mut defaults = BTreeMap::new();
        for source in classes {
            class_defaults(source, &mut defaults);
        }
        Self {
            robots: robots(bindings, &defaults),
        }
    }
    fn script(&self, robot: &str) -> Option<&Script> {
        self.robots.get(robot)?.as_ref()
    }
    /// The controls that it presses while an opponent is in the named SmartZone.
    pub fn triggers(&self, robot: &str, zone: &str) -> &[String] {
        let zone = zone.trim();
        self.script(robot)
            .filter(|script| {
                !zone.is_empty()
                    && script
                        .zone
                        .as_ref()
                        .is_some_and(|n| n.trim().eq_ignore_ascii_case(zone))
            })
            .and_then(|script| script.triggers.as_deref())
            .unwrap_or_default()
    }
    /// `None` for a robot that has no script.
    pub fn overturned(&self, robot: &str) -> Option<Overturned> {
        let script = self.script(robot)?;
        if script.invertible {
            Some(Overturned::FightsOn)
        } else if script.own_invert_handler {
            script.triggers.clone().map(Overturned::Strikes)
        } else {
            Some(Overturned::DrivesAbout)
        }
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
    def InvertHandler(self):
        while 1:
            for trigger in self.triggers: self.Input(trigger, 0, 1)
class Lifter(AI.SuperAI):
    def __init__(self, **args):
        self.zone = "flip"
        self.trigger = "Flip"
    def InvertHandler(self):
        while 1: self.Input(self.trigger, 0, 1)
class Turner(AI.SuperAI):
    def __init__(self, **args):
        self.zone = "whipzone"
        if 'zone' in args: self.zone = args['zone']
class Whirler(AI.SuperAI):
    def __init__(self, **args):
        self.trigger = 'Spin'
"#;
    const BINDINGS: &str = r#"
def load(list):
    # list.append( ("Paws", "Lifter", {}) )
    list.append( ("Paws", "Striker", { 'radius':1.4, 'triggers': ['LeftPaw', "RightPaw"], 'weapons': (13, 14) }) )
    list.append( ("Spin's Arm", "Turner", { 'zone': "swing", 'nose' : -math.pi / 2 }) )
    list.append( ("Plain", "Striker", {}) )
    list.append( ("Odd", "NoSuchClass", {
        'zone': "weapon", 'triggers': ['Fire'] }) )
    list.append( ("Single", "Lifter", { 'trigger': 'Up' }) )
    list.append( ("Top", "Whirler", {}) )
    list.append( ("Either Way", "Striker", { 'invertible': True, 'turn': 20 }) )
    list.append( ("One Way", "Striker", { 'invertible': False }) )
"#;
    #[test]
    fn robot_entries_override_class_defaults_and_comments_are_ignored() {
        let z = AiScripts::parse(BINDINGS, [CLASSES]);
        assert_eq!(z.triggers("Paws", "Weapon"), ["LeftPaw", "RightPaw"]);
        assert!(z.triggers("PAWS", "weapon").is_empty());
        assert_eq!(z.triggers("Plain", "weapon"), ["Fire"]);
        assert_eq!(z.triggers("Single", "flip"), ["Up"]);
        // This class turns the whole robot; it presses nothing for its zone.
        assert!(z.triggers("Spin's Arm", "swing").is_empty());
        assert!(z.triggers("Someone", "whipzone").is_empty());
        assert!(z.triggers("Odd", "weapon").is_empty());
        assert!(z.triggers("Someone", " weapon ").is_empty());
        assert!(z.triggers("Plain", "flip").is_empty());
        assert!(z.triggers("Someone", "later").is_empty());
        assert!(z.triggers("Someone", "").is_empty());
    }
    #[test]
    fn a_script_says_what_its_robot_does_upside_down() {
        let strikes = |controls: &[&str]| {
            let controls = controls.iter().map(|c| c.to_string()).collect();
            Some(Overturned::Strikes(controls))
        };
        let scripts = AiScripts::parse(BINDINGS, [CLASSES]);
        assert_eq!(
            scripts.overturned("Paws"),
            strikes(&["LeftPaw", "RightPaw"])
        );
        assert_eq!(scripts.overturned("Plain"), strikes(&["Fire"]));
        assert_eq!(scripts.overturned("Single"), strikes(&["Up"]));
        assert_eq!(scripts.overturned("Top"), Some(Overturned::DrivesAbout));
        assert_eq!(scripts.overturned("Either Way"), Some(Overturned::FightsOn));
        assert_eq!(scripts.overturned("One Way"), strikes(&["Fire"]));
        for unscripted in ["Odd", "PAWS", "Someone"] {
            assert_eq!(scripts.overturned(unscripted), None, "{unscripted}");
        }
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
                AiScripts::parse(bindings, [class])
                    .triggers("A", "weapon")
                    .is_empty()
            );
        }
        let none = AiScripts::load(Path::new("/nonexistent"));
        assert!(none.triggers("Scout", "flip").is_empty());
    }
    #[test]
    fn only_the_first_matching_robot_supplies_a_script() {
        let z = AiScripts::parse(
            "list.append(('Mine','Lifter'))\nlist.append(('Mine','Striker'))\nlist.append(('Other','Missing'))\nlist.append(('Other','Lifter'))",
            [CLASSES],
        );
        assert_eq!(z.triggers("Mine", "flip"), ["Flip"]);
        assert!(z.triggers("Mine", "weapon").is_empty());
        assert!(z.triggers("Other", "flip").is_empty());
    }
}
