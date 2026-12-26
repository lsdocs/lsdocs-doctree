# lsdocs-doctree

Part of [lsdocs](https://github.com/lsdocs), a documentation processor
built on an LSP-style protocol, whose parsers, transformers and renderers
are plugins.

The document tree every lsdocs plugin exchanges: `Document`, `Node` (the
core node kinds, `Directive` and `Role` for syntax a plugin defines, and
`Custom` for nodes plugins make), byte-offset `Span`s and front-matter
metadata, with serde only. The serialized shape is part of the wire
protocol (see `spec/wire.md` in
[lsdocs-protocol](https://github.com/lsdocs/lsdocs-protocol)), and the
crate's documentation describes the shape every parser produces (nested
sections, explicit ids only, link targets).

## Known limitations

- No inline kinds for `abbreviation`, `acronym` or classed `inline` spans:
  parsers write an inline `custom` node (`inline: true`), which renderers
  draw as an inline element, or only the text.
- Topic and sidebar titles have no node of their own (parsers write bold
  paragraphs).

## TODO

