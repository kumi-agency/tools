use super::{File, Head, MAX_DEPTH, members};
use crate::syntax::{Kind, Symbol};

const SETTINGS: [&str; 7] = [
    "edition",
    "extensions",
    "import",
    "option",
    "package",
    "reserved",
    "syntax",
];

const LEADING: [&str; 5] = ["export", "local", "optional", "repeated", "required"];

struct Holder<'a> {
    symbol: Option<usize>,
    kind: Kind,
    names: Vec<&'a str>,
}

pub fn symbols(file: &File) -> Vec<Symbol> {
    let mut symbols: Vec<Symbol> = Vec::new();
    let mut holder_of: Vec<Option<usize>> = Vec::with_capacity(file.items.len());
    let mut holders: Vec<Holder> = Vec::new();
    for item in &file.items {
        let around = item.parent.and_then(|parent| holder_of[parent]);
        let mut own = None;
        let mut head = item.head.clone().peekable();
        while item.body.is_some()
            && head
                .next_if(|first| LEADING.contains(&file.of(*first)))
                .is_some()
        {}
        if let Some(word) = head.next().map(|first| file.of(first)) {
            let name = head.next().map(|second| file.of(second));
            if let ("group", Some(name), Some(around)) = (word, name, around) {
                holders[around].names.push(name);
            }
            let kind = match word {
                "group" | "message" => Some(Kind::Message),
                "enum" => Some(Kind::Enum),
                "service" => Some(Kind::Service),
                "extend" => Some(Kind::Extension),
                _ => None,
            };
            let outer = around.and_then(|around| holders[around].symbol);
            let nested = |name: &str| match outer {
                Some(outer) => (format!("{}::{name}", symbols[outer].name), 1),
                None => (name.to_owned(), 0),
            };
            let is_deep = outer.is_some_and(|outer| symbols[outer].depth >= MAX_DEPTH);
            if item.body.is_some() && (word == "oneof" || is_deep) {
                own = around;
            } else if let (Some(kind), Some(name), true) = (kind, name, item.body.is_some()) {
                let (name, inner) = match kind {
                    Kind::Extension => (name.trim_start_matches('.').replace('.', "::"), 0),
                    _ => nested(name),
                };
                let depth = outer.map_or(0, |outer| symbols[outer].depth + inner);
                let head = Head {
                    kind,
                    name,
                    depth,
                    signature: String::new(),
                };
                symbols.push(file.symbol(&item.pieces, head));
                holders.push(Holder {
                    symbol: Some(symbols.len() - 1),
                    kind,
                    names: Vec::new(),
                });
                own = Some(holders.len() - 1);
            } else if let ("rpc", Some(name), Some(outer)) = (word, name, outer) {
                let signature = file.joined(item.head.start + 2..item.head.end);
                let head = Head {
                    kind: Kind::Rpc,
                    name: nested(name).0,
                    depth: symbols[outer].depth + 1,
                    signature,
                };
                symbols.push(file.symbol(&item.pieces, head));
            } else if let Some(around) = around
                && !SETTINGS.contains(&word)
                && let Some(equals) = file.first_mark(item.head.clone(), b'=')
                && equals > item.head.start
            {
                holders[around].names.push(file.of(equals - 1));
            }
        }
        holder_of.push(own);
    }
    for holder in holders {
        let signature = match holder.kind {
            Kind::Service => continue,
            Kind::Enum => members("value", &holder.names),
            _ => members("field", &holder.names),
        };
        if let Some(symbol) = holder.symbol {
            symbols[symbol].signature = signature;
        }
    }
    symbols
}
