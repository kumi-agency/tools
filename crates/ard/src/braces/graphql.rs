use std::ops::Range;

use super::{File, Head, Token, members};
use crate::syntax::{Kind, Symbol};

const ROOTS: [&str; 3] = ["Mutation", "Query", "Subscription"];

struct Definition<'a> {
    kind: Kind,
    word: &'a str,
    name: &'a str,
    rest: Range<usize>,
    body: Option<Range<usize>>,
}

pub fn symbols(file: &File) -> Vec<Symbol> {
    let items = file.items.iter().filter(|item| item.parent.is_none());
    let definitions: Vec<_> = items
        .filter_map(|item| {
            Some((
                item,
                definition(file, item.head.clone(), item.body.clone())?,
            ))
        })
        .collect();
    let schemas = definitions.iter().filter(|(_, one)| one.word == "schema");
    let named = schemas
        .filter_map(|(_, one)| one.body.clone())
        .flat_map(|body| {
            let types = body.filter(|index| file.is_word(*index) && *index > 0);
            types.filter(|index| file.pieces[*index - 1].is(b':'))
        });
    let roots: Vec<&str> = named.map(|index| file.of(index)).chain(ROOTS).collect();
    let mut symbols = Vec::new();
    for (item, one) in &definitions {
        let is_root = one.word == "type" && roots.contains(&one.name);
        let head = Head {
            kind: one.kind,
            name: one.name.to_owned(),
            depth: 0,
            signature: signature(file, one, is_root),
        };
        symbols.push(file.symbol(&item.pieces, head));
        if let (true, Some(body)) = (is_root, &one.body) {
            symbols.extend(fields(file, one.name, body));
        }
    }
    symbols
}

fn definition<'a>(
    file: &File<'a>,
    head: Range<usize>,
    body: Option<Range<usize>>,
) -> Option<Definition<'a>> {
    let mut words = head
        .clone()
        .filter(|index| file.pieces[*index].token != Token::Text);
    let Some(mut first) = words.next() else {
        return body.map(|body| Definition {
            kind: Kind::Query,
            word: "query",
            name: "",
            rest: head.end..head.end,
            body: Some(body),
        });
    };
    let is_extension = file.of(first) == "extend";
    if is_extension {
        first = words.next()?;
    }
    let word = file.of(first);
    let kind = match word {
        _ if is_extension => Kind::Extension,
        "type" => Kind::Type,
        "interface" => Kind::Interface,
        "input" => Kind::Input,
        "enum" => Kind::Enum,
        "union" => Kind::Union,
        "scalar" => Kind::Scalar,
        "directive" => Kind::Directive,
        "schema" => Kind::Schema,
        "query" => Kind::Query,
        "mutation" => Kind::Mutation,
        "subscription" => Kind::Subscription,
        "fragment" => Kind::Fragment,
        _ => return None,
    };
    let is_operation = matches!(word, "query" | "mutation" | "subscription");
    let mut name = words.next().filter(|_| word != "schema");
    if word == "directive" && name.is_some_and(|name| file.pieces[name].is(b'@')) {
        name = words.next();
    }
    let name = name.filter(|name| file.is_word(*name));
    if name.is_none() && !is_operation && word != "schema" {
        return None;
    }
    Some(Definition {
        kind,
        word,
        name: name.map_or(if is_operation { "" } else { word }, |name| file.of(name)),
        rest: name.unwrap_or(first) + 1..head.end,
        body,
    })
}

fn signature(file: &File, one: &Definition, is_root: bool) -> String {
    let rest = file.joined(one.rest.clone());
    let body = one.body.clone().unwrap_or(one.rest.end..one.rest.end);
    let own = match one.word {
        "type" | "interface" | "input" | "schema" if is_root => {
            format!("{} fields", starts(file, body, false).len())
        }
        "type" | "interface" | "input" | "schema" => {
            let names = starts(file, body, false);
            let names: Vec<&str> = names.iter().map(|(name, _)| file.of(*name)).collect();
            members("field", &names)
        }
        "enum" => {
            let names = starts(file, body, true);
            let names: Vec<&str> = names.iter().map(|(name, _)| file.of(*name)).collect();
            members("value", &names)
        }
        _ => return rest.trim_start_matches(['=', ' ', '|']).to_owned(),
    };
    if rest.is_empty() {
        own
    } else {
        format!("{rest} | {own}")
    }
}

fn starts(file: &File, body: Range<usize>, is_enum: bool) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let mut depth = 0_usize;
    for index in body.clone() {
        let piece = &file.pieces[index];
        match piece.token {
            Token::Mark(b'(' | b'[' | b'{') => depth += 1,
            Token::Mark(b')' | b']' | b'}') => depth = depth.saturating_sub(1),
            Token::Word if depth == 0 => {
                let before = (index > body.start).then(|| &file.pieces[index - 1]);
                let next = file.pieces[..body.end].get(index + 1);
                let is_field = next.is_some_and(|next| next.is(b':') || next.is(b'('));
                if (is_enum || is_field) && !before.is_some_and(|before| before.is(b'@')) {
                    let is_told = before.is_some_and(|before| before.token == Token::Text);
                    found.push((index, index - usize::from(is_told)));
                }
            }
            _ => {}
        }
    }
    found
}

fn fields(file: &File, around: &str, body: &Range<usize>) -> Vec<Symbol> {
    let starts = starts(file, body.clone(), false);
    let ends = starts.iter().skip(1).map(|(_, start)| *start);
    let ends = ends.chain([body.end]);
    let fields = starts.iter().zip(ends).map(|((name, start), end)| {
        let head = Head {
            kind: Kind::Field,
            name: format!("{around}::{}", file.of(*name)),
            depth: 1,
            signature: file.joined(name + 1..end),
        };
        file.symbol(&(*start..end), head)
    });
    fields.collect()
}
