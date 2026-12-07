//! Where a named post-event ends: one written as a command, `\f`, `\trill`,
//! `\markup { … }` or `\tweak X-offset #2 \mp`, attached to the note before it.
//!
//! Shared by the two places that need to step over a note's post-events
//! without reading them: the note analyser, which folds them into the note's
//! span, and the command parser, which takes a braceless note as a command's
//! music argument (`\repeat percent 4 c2-\tweak X-offset #1 \p`). Both have to
//! agree on where one ends, or what one consumes the other reads as notes.

use tree_sitter::Node;

/// Consumes the named post-event at `children[*i]`, which must be an
/// `escaped_word`, with its arguments: a markup's block, string or Scheme
/// argument (see [`markup_arguments`]), or a tweak's property, value and the
/// post-event it tweaks (see [`tweak_arguments`]). Returns where it ends.
pub(crate) fn named(children: &[Node], i: &mut usize, src: &str) -> usize {
    let word = children[*i];
    *i += 1;
    match &src[word.start_byte()..word.end_byte()] {
        "\\markup" | "\\markuplist" => markup_arguments(children, i, word.end_byte()),
        "\\tweak" => tweak_arguments(children, i, word.end_byte(), src),
        _ => word.end_byte(),
    }
}

/// Consumes what follows a post-event `\markup` at `children[*i]`: its block,
/// string or Scheme argument, after any markup commands chained in front of it
/// (`\markup \tiny \column { … }`). Returns where the markup ends, or `end` if
/// nothing follows it.
///
/// Only a chain of commands with nothing between them is followed to its
/// argument. Once a command takes an argument of its own (`\markup
/// \with-color #red { … }`), whether a block after it belongs to the markup
/// depends on how many arguments the command takes, which isn't known here;
/// so `\markup \musicglyph #"scripts.ufermata"` stops at its Scheme argument
/// rather than swallowing the music that follows it, and `\with-color`'s block
/// is left loose.
fn markup_arguments(children: &[Node], i: &mut usize, mut end: usize) -> usize {
    while let Some(&command) = children.get(*i).filter(|n| n.kind() == "escaped_word") {
        end = command.end_byte();
        *i += 1;
    }
    if let Some(&arg) = children.get(*i).filter(|n| is_markup_argument(n.kind())) {
        end = arg.end_byte();
        *i += 1;
    }
    end
}

/// Consumes the property and value of a post-event `\tweak` at `children[*i]`
/// (`-\tweak X-offset #2 \mp`), and the post-event it tweaks if that is a
/// named one (`\mp`, `\markup …`, another `\tweak`). Returns where the last of
/// them ends, or `end` if nothing follows the `\tweak`.
///
/// A tweaked post-event introduced by a direction (`-\tweak … ^"text"`), a
/// dynamic (`\>`) or a spanner (`(`) is left for the caller, which reads those
/// wherever they are.
fn tweak_arguments(children: &[Node], i: &mut usize, mut end: usize, src: &str) -> usize {
    // The property: `X-offset`, `Stem.X-offset` or `#'X-offset`.
    let Some(&property) = children.get(*i).filter(|n| {
        matches!(
            n.kind(),
            "symbol" | "property_expression" | "embedded_scheme"
        )
    }) else {
        return end;
    };
    end = property.end_byte();
    *i += 1;

    // The value: Scheme (`#2`, `##t`, `#'(0 . 1)`), or a number, which a
    // negative one is split into a `-` and its digits for.
    let Some(&value) = children.get(*i) else {
        return end;
    };
    let value = match value.kind() {
        "embedded_scheme" | "unsigned_integer" | "decimal_number" | "string" => Some(value),
        "punctuation" if &src[value.start_byte()..value.end_byte()] == "-" => children
            .get(*i + 1)
            .filter(|n| matches!(n.kind(), "unsigned_integer" | "decimal_number"))
            .filter(|n| n.start_byte() == value.end_byte())
            .copied()
            .inspect(|_| *i += 1),
        _ => None,
    };
    let Some(value) = value else {
        return end;
    };
    end = value.end_byte();
    *i += 1;

    match children.get(*i) {
        Some(target) if target.kind() == "escaped_word" => named(children, i, src),
        _ => end,
    }
}

/// Node kinds that can stand as the argument of a `\markup` post-event: a `{ }`
/// block, a quoted string, or embedded Scheme.
fn is_markup_argument(kind: &str) -> bool {
    matches!(kind, "expression_block" | "string" | "embedded_scheme")
}
