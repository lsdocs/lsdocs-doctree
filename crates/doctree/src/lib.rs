//! Document tree (AST) types: nodes, spans and metadata.
//!
//! A [`Document`] is what a parser produces and what transformers and
//! renderers consume. Every type here crosses process boundaries, so the
//! serialized shape is part of the public API:
//!
//! - Nodes are tagged by a `type` field, e.g. `{"type": "heading", "level": 1,
//!   "children": [...]}`.
//! - Field names are `snake_case`.
//! - Optional fields are omitted when empty, and unknown fields are ignored
//!   when reading, so new fields can be added without breaking older plugins.
//!
//! Parsers represent directives and roles as [`Node::Directive`] and
//! [`Node::Role`], selected as `"directive:<name>"` and `"role:<name>"`;
//! the plugin that defines one replaces it with the nodes it stands for.
//! [`Node::Custom`] is only for nodes plugins make.
//!
//! ## The shape every parser produces
//!
//! Parsers for any source format hand transformers the same shape:
//!
//! - **Sections nest.** Content under a title is wrapped in a
//!   [`Node::Section`] whose first child is the title [`Heading`], with
//!   subsections nested inside it. A section's anchor id is
//!   [`Section::id`]; [`Heading::id`] is only for headings outside the
//!   section tree (e.g. inside a block quote). Content before the first
//!   title stays at the top level.
//! - **Ids are explicit or left out.** Parsers set ids the author wrote
//!   (e.g. `{#id}` in Markdown, labels in reStructuredText). The host gives
//!   every other section a unique id derived from its title after parsing.
//! - **Cross-document links carry a [`LinkTarget`].** The host fills it in
//!   for relative links to other documents; parsers set it for references
//!   that are not paths, such as labels.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// An arbitrary structured value, as found in front matter or plugin data.
pub type Value = serde_json::Value;

/// Document-level metadata, such as front matter.
pub type Metadata = BTreeMap<String, Value>;

/// A byte range within the text of a file.
///
/// Offsets count UTF-8 bytes from the start of the file, and `end` is
/// exclusive. The file is the enclosing [`Document::source`], unless
/// `source` names another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Span {
    /// Offset of the first byte.
    pub start: u32,
    /// Offset one past the last byte.
    pub end: u32,
    /// The file, for content that a plugin brought in from another one (a
    /// doc comment): its index in [`Document::sources`]. Only the spans of
    /// a document's nodes, and of problems reported with it, have one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<u32>,
}

impl Span {
    /// Creates a span from `start` (inclusive) to `end` (exclusive), in the
    /// document's own source.
    pub const fn new(start: u32, end: u32) -> Self {
        Self {
            start,
            end,
            source: None,
        }
    }

    /// This span, in the file [`Document::add_source`] gave the index
    /// `source`.
    #[must_use]
    pub const fn in_source(self, source: u32) -> Self {
        Self {
            source: Some(source),
            ..self
        }
    }
}

/// A parsed source document.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Document {
    /// Path of the source file, relative to the site's source directory,
    /// with `/` separators.
    pub source: String,
    /// The other files that parts of the content come from, which
    /// [`Span::source`] counts from 0: relative to the site's source
    /// directory, or absolute for a file outside it, with `/` separators.
    /// Files are only ever added at the end (see [`Document::add_source`]):
    /// spans keep their meaning. They have none in another document.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<String>,
    /// Front matter and other document-level data.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: Metadata,
    /// Top-level nodes.
    #[serde(default)]
    pub children: Vec<Node>,
}

impl Document {
    /// Creates an empty document for the given source path.
    pub fn new(source: impl Into<String>) -> Self {
        Self {
            source: source.into(),
            ..Self::default()
        }
    }

    /// The index of the file `path` in [`Document::sources`], for
    /// [`Span::in_source`]; it is added if it is not there.
    pub fn add_source(&mut self, path: &str) -> u32 {
        let at = self.sources.iter().position(|s| s == path);
        let at = at.unwrap_or_else(|| {
            self.sources.push(path.to_owned());
            self.sources.len() - 1
        });
        u32::try_from(at).unwrap_or(u32::MAX)
    }

    /// The file `span`, one of this document's nodes', is in; `None` if it
    /// names one the document does not list.
    pub fn source_of(&self, span: Span) -> Option<&str> {
        match span.source {
            None => Some(&self.source),
            Some(at) => self.sources.get(at as usize).map(String::as_str),
        }
    }

    /// Iterates over every node in the document, depth first, parents before
    /// children.
    pub fn descendants(&self) -> Descendants<'_> {
        Descendants {
            stack: self.children.iter().rev().collect(),
        }
    }

    /// The document's title: its `title` metadata if that is a string, else
    /// the text of its first heading.
    pub fn title(&self) -> Option<String> {
        self.metadata
            .get("title")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| {
                self.descendants().find_map(|n| match n {
                    Node::Heading(h) => Some(plain_text(&h.children)),
                    _ => None,
                })
            })
    }
}

/// The text of `nodes` without markup: text, inline code and image alt
/// text, in order. Blocks of code are left out.
pub fn plain_text(nodes: &[Node]) -> String {
    let mut out = String::new();
    for node in nodes {
        match node {
            Node::Text(t) => out.push_str(&t.value),
            Node::InlineCode(c) => out.push_str(&c.value),
            Node::Image(i) => out.push_str(&i.alt),
            Node::CodeBlock(_) => {}
            other => out.push_str(&plain_text(other.children())),
        }
    }
    out
}

/// Depth-first iterator returned by [`Document::descendants`] and
/// [`Node::descendants`].
#[derive(Debug, Clone)]
pub struct Descendants<'a> {
    stack: Vec<&'a Node>,
}

impl<'a> Iterator for Descendants<'a> {
    type Item = &'a Node;

    fn next(&mut self) -> Option<Self::Item> {
        let node = self.stack.pop()?;
        self.stack.extend(node.children().iter().rev());
        Some(node)
    }
}

/// A node in the document tree.
///
/// Serialized with a `type` tag holding the [`Node::kind`] name, for core
/// kinds, followed by the variant's fields.
// Deserializing is hand-written (see the `de` module) because serde's
// derived decoder for internally tagged enums buffers every node before
// reading it, which made decoding several times slower than encoding.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Node {
    /// A titled section; by convention its first child is a [`Heading`].
    Section(Section),
    /// A heading.
    Heading(Heading),
    /// A paragraph.
    Paragraph(Paragraph),
    /// A bulleted or numbered list whose children are list items.
    List(List),
    /// An item of a [`List`].
    ListItem(ListItem),
    /// A block quote.
    BlockQuote(BlockQuote),
    /// A block of code or preformatted text.
    CodeBlock(CodeBlock),
    /// A table whose children are table rows.
    Table(Table),
    /// A row of a [`Table`] whose children are table cells.
    TableRow(TableRow),
    /// A cell of a [`TableRow`].
    TableCell(TableCell),
    /// A horizontal rule.
    ThematicBreak(ThematicBreak),
    /// Content passed through verbatim to renderers of a matching format,
    /// such as inline HTML in Markdown.
    Raw(Raw),
    /// Plain text.
    Text(Text),
    /// Emphasized (usually italic) text.
    Emphasis(Emphasis),
    /// Strongly emphasized (usually bold) text.
    Strong(Strong),
    /// Subscript text.
    Subscript(Subscript),
    /// Superscript text.
    Superscript(Superscript),
    /// Inline code.
    InlineCode(InlineCode),
    /// A hyperlink.
    Link(Link),
    /// An image.
    Image(Image),
    /// A hard line break.
    LineBreak(LineBreak),
    /// A callout such as a note or warning.
    Admonition(Admonition),
    /// A list of terms and their descriptions: children alternate between
    /// [`Node::DefinitionTerm`] and one or more
    /// [`Node::DefinitionDescription`]s.
    DefinitionList(DefinitionList),
    /// A term in a [`DefinitionList`].
    DefinitionTerm(DefinitionTerm),
    /// The description of the term before it in a [`DefinitionList`].
    DefinitionDescription(DefinitionDescription),
    /// A reference to a footnote, e.g. `[^1]`.
    FootnoteReference(FootnoteReference),
    /// The text of a footnote.
    FootnoteDefinition(FootnoteDefinition),
    /// A mathematical formula, inline or on its own line.
    Math(Math),
    /// Content (usually an image) with an optional [`Node::Caption`] as its
    /// last child.
    Figure(Figure),
    /// The caption of a [`Figure`].
    Caption(Caption),
    /// A link target with no content of its own, e.g. a reStructuredText
    /// label in front of a paragraph.
    Anchor(Anchor),
    /// A cross-reference no plugin has resolved yet, e.g. `:py:func:` to an
    /// object documented elsewhere. Resolvers replace it with a link, or
    /// leave it for a later one; the host unwraps what is left, and reports
    /// it unless it is [optional](PendingReference::optional).
    PendingReference(PendingReference),
    /// An anchor naming a documented object (domain, kind, name), so that
    /// inventories of the site can list it. Otherwise like
    /// [`Node::Anchor`].
    ObjectTarget(ObjectTarget),
    /// A directive as written in the source, e.g. `.. note::` in
    /// reStructuredText, left for the plugin that defines it.
    Directive(Directive),
    /// A role as written in the source, e.g. `` :py:func:`f` ``, left for
    /// the plugin that defines it.
    Role(Role),
    /// A node kind defined by a plugin rather than by lsdocs.
    Custom(Custom),
}

impl Node {
    /// The name plugins use to select this node, e.g. in transformer
    /// capabilities: the `type` tag for core kinds (`"heading"`),
    /// `"directive:<name>"` and `"role:<name>"` for syntax nodes, or
    /// `"custom:<kind>"` for custom nodes.
    pub fn kind(&self) -> std::borrow::Cow<'static, str> {
        use std::borrow::Cow::{Borrowed, Owned};
        Borrowed(match self {
            Node::Section(_) => "section",
            Node::Heading(_) => "heading",
            Node::Paragraph(_) => "paragraph",
            Node::List(_) => "list",
            Node::ListItem(_) => "list_item",
            Node::BlockQuote(_) => "block_quote",
            Node::CodeBlock(_) => "code_block",
            Node::Table(_) => "table",
            Node::TableRow(_) => "table_row",
            Node::TableCell(_) => "table_cell",
            Node::ThematicBreak(_) => "thematic_break",
            Node::Raw(_) => "raw",
            Node::Text(_) => "text",
            Node::Emphasis(_) => "emphasis",
            Node::Strong(_) => "strong",
            Node::Subscript(_) => "subscript",
            Node::Superscript(_) => "superscript",
            Node::InlineCode(_) => "inline_code",
            Node::Link(_) => "link",
            Node::Image(_) => "image",
            Node::LineBreak(_) => "line_break",
            Node::Admonition(_) => "admonition",
            Node::DefinitionList(_) => "definition_list",
            Node::DefinitionTerm(_) => "definition_term",
            Node::DefinitionDescription(_) => "definition_description",
            Node::FootnoteReference(_) => "footnote_reference",
            Node::FootnoteDefinition(_) => "footnote_definition",
            Node::Math(_) => "math",
            Node::Figure(_) => "figure",
            Node::Caption(_) => "caption",
            Node::Anchor(_) => "anchor",
            Node::PendingReference(_) => "pending_reference",
            Node::ObjectTarget(_) => "object_target",
            Node::Directive(d) => return Owned(format!("directive:{}", d.name)),
            Node::Role(r) => return Owned(format!("role:{}", r.name)),
            Node::Custom(c) => return Owned(format!("custom:{}", c.kind)),
        })
    }

    /// Where this node came from in the source, if known.
    pub fn span(&self) -> Option<Span> {
        match self {
            Node::Section(n) => n.span,
            Node::Heading(n) => n.span,
            Node::Paragraph(n) => n.span,
            Node::List(n) => n.span,
            Node::ListItem(n) => n.span,
            Node::BlockQuote(n) => n.span,
            Node::CodeBlock(n) => n.span,
            Node::Table(n) => n.span,
            Node::TableRow(n) => n.span,
            Node::TableCell(n) => n.span,
            Node::ThematicBreak(n) => n.span,
            Node::Raw(n) => n.span,
            Node::Text(n) => n.span,
            Node::Emphasis(n) => n.span,
            Node::Strong(n) => n.span,
            Node::Subscript(n) => n.span,
            Node::Superscript(n) => n.span,
            Node::InlineCode(n) => n.span,
            Node::Link(n) => n.span,
            Node::Image(n) => n.span,
            Node::LineBreak(n) => n.span,
            Node::Admonition(n) => n.span,
            Node::DefinitionList(n) => n.span,
            Node::DefinitionTerm(n) => n.span,
            Node::DefinitionDescription(n) => n.span,
            Node::FootnoteReference(n) => n.span,
            Node::FootnoteDefinition(n) => n.span,
            Node::Math(n) => n.span,
            Node::Figure(n) => n.span,
            Node::Caption(n) => n.span,
            Node::Anchor(n) => n.span,
            Node::PendingReference(n) => n.span,
            Node::ObjectTarget(n) => n.span,
            Node::Directive(n) => n.span,
            Node::Role(n) => n.span,
            Node::Custom(n) => n.span,
        }
    }

    /// Mutable access to where this node came from, e.g. to move spans
    /// found in a piece of text to where that piece is in the source.
    pub fn span_mut(&mut self) -> &mut Option<Span> {
        match self {
            Node::Section(n) => &mut n.span,
            Node::Heading(n) => &mut n.span,
            Node::Paragraph(n) => &mut n.span,
            Node::List(n) => &mut n.span,
            Node::ListItem(n) => &mut n.span,
            Node::BlockQuote(n) => &mut n.span,
            Node::CodeBlock(n) => &mut n.span,
            Node::Table(n) => &mut n.span,
            Node::TableRow(n) => &mut n.span,
            Node::TableCell(n) => &mut n.span,
            Node::ThematicBreak(n) => &mut n.span,
            Node::Raw(n) => &mut n.span,
            Node::Text(n) => &mut n.span,
            Node::Emphasis(n) => &mut n.span,
            Node::Strong(n) => &mut n.span,
            Node::Subscript(n) => &mut n.span,
            Node::Superscript(n) => &mut n.span,
            Node::InlineCode(n) => &mut n.span,
            Node::Link(n) => &mut n.span,
            Node::Image(n) => &mut n.span,
            Node::LineBreak(n) => &mut n.span,
            Node::Admonition(n) => &mut n.span,
            Node::DefinitionList(n) => &mut n.span,
            Node::DefinitionTerm(n) => &mut n.span,
            Node::DefinitionDescription(n) => &mut n.span,
            Node::FootnoteReference(n) => &mut n.span,
            Node::FootnoteDefinition(n) => &mut n.span,
            Node::Math(n) => &mut n.span,
            Node::Figure(n) => &mut n.span,
            Node::Caption(n) => &mut n.span,
            Node::Anchor(n) => &mut n.span,
            Node::PendingReference(n) => &mut n.span,
            Node::ObjectTarget(n) => &mut n.span,
            Node::Directive(n) => &mut n.span,
            Node::Role(n) => &mut n.span,
            Node::Custom(n) => &mut n.span,
        }
    }

    /// This node's children; empty for leaf kinds.
    pub fn children(&self) -> &[Node] {
        match self {
            Node::Section(n) => &n.children,
            Node::Heading(n) => &n.children,
            Node::Paragraph(n) => &n.children,
            Node::List(n) => &n.children,
            Node::ListItem(n) => &n.children,
            Node::BlockQuote(n) => &n.children,
            Node::Table(n) => &n.children,
            Node::TableRow(n) => &n.children,
            Node::TableCell(n) => &n.children,
            Node::Emphasis(n) => &n.children,
            Node::Strong(n) => &n.children,
            Node::Subscript(n) => &n.children,
            Node::Superscript(n) => &n.children,
            Node::Link(n) => &n.children,
            Node::Admonition(n) => &n.children,
            Node::DefinitionList(n) => &n.children,
            Node::DefinitionTerm(n) => &n.children,
            Node::DefinitionDescription(n) => &n.children,
            Node::FootnoteDefinition(n) => &n.children,
            Node::Figure(n) => &n.children,
            Node::Caption(n) => &n.children,
            Node::Directive(n) => &n.children,
            Node::Role(n) => &n.children,
            Node::Custom(n) => &n.children,
            Node::PendingReference(n) => &n.children,
            Node::CodeBlock(n) => &n.children,
            Node::ThematicBreak(_)
            | Node::Raw(_)
            | Node::Text(_)
            | Node::InlineCode(_)
            | Node::Image(_)
            | Node::LineBreak(_)
            | Node::FootnoteReference(_)
            | Node::Math(_)
            | Node::Anchor(_)
            | Node::ObjectTarget(_) => &[],
        }
    }

    /// Mutable access to this node's children, or `None` for leaf kinds.
    /// Those of a [`Node::CodeBlock`] are its `value` again: see
    /// [`CodeBlock::children`].
    pub fn children_mut(&mut self) -> Option<&mut Vec<Node>> {
        match self {
            Node::Section(n) => Some(&mut n.children),
            Node::Heading(n) => Some(&mut n.children),
            Node::Paragraph(n) => Some(&mut n.children),
            Node::List(n) => Some(&mut n.children),
            Node::ListItem(n) => Some(&mut n.children),
            Node::BlockQuote(n) => Some(&mut n.children),
            Node::Table(n) => Some(&mut n.children),
            Node::TableRow(n) => Some(&mut n.children),
            Node::TableCell(n) => Some(&mut n.children),
            Node::Emphasis(n) => Some(&mut n.children),
            Node::Strong(n) => Some(&mut n.children),
            Node::Subscript(n) => Some(&mut n.children),
            Node::Superscript(n) => Some(&mut n.children),
            Node::Link(n) => Some(&mut n.children),
            Node::Admonition(n) => Some(&mut n.children),
            Node::DefinitionList(n) => Some(&mut n.children),
            Node::DefinitionTerm(n) => Some(&mut n.children),
            Node::DefinitionDescription(n) => Some(&mut n.children),
            Node::FootnoteDefinition(n) => Some(&mut n.children),
            Node::Figure(n) => Some(&mut n.children),
            Node::Caption(n) => Some(&mut n.children),
            Node::Directive(n) => Some(&mut n.children),
            Node::Role(n) => Some(&mut n.children),
            Node::Custom(n) => Some(&mut n.children),
            Node::PendingReference(n) => Some(&mut n.children),
            Node::CodeBlock(n) => Some(&mut n.children),
            Node::ThematicBreak(_)
            | Node::Raw(_)
            | Node::Text(_)
            | Node::InlineCode(_)
            | Node::Image(_)
            | Node::LineBreak(_)
            | Node::FootnoteReference(_)
            | Node::Math(_)
            | Node::Anchor(_)
            | Node::ObjectTarget(_) => None,
        }
    }

    /// The anchor id this node defines without content of its own: an
    /// [`Node::Anchor`]'s or an [`Node::ObjectTarget`]'s.
    pub fn anchor_id(&self) -> Option<&str> {
        match self {
            Node::Anchor(n) => Some(&n.id),
            Node::ObjectTarget(n) => Some(&n.id),
            _ => None,
        }
    }

    /// Iterates over this node and everything below it, depth first.
    pub fn descendants(&self) -> Descendants<'_> {
        Descendants { stack: vec![self] }
    }
}

mod de {
    //! A [`Deserialize`] for [`Node`] that reads the `type` tag first, then
    //! decodes the rest of the map straight into the variant's struct.
    //!
    //! Our encoder always writes `type` first, so this is the usual path. A
    //! map whose first key is something else (e.g. a node built in Python or
    //! JavaScript with its keys in another order) is buffered as JSON and
    //! decoded from that.

    use std::fmt;

    use serde::de::value::MapAccessDeserializer;
    use serde::de::{self, Deserialize, Deserializer, MapAccess, Visitor};

    use super::*;

    /// Decodes the variant named `tag` from `d`, a map without the tag.
    macro_rules! variants {
        ($tag:expr, $d:expr, $( $name:literal => $variant:ident ),* $(,)?) => {
            match $tag {
                $( $name => $variant::deserialize($d).map(Node::$variant), )*
                other => Err(de::Error::unknown_variant(other, &[$($name),*])),
            }
        };
    }

    fn variant<'de, D: Deserializer<'de>>(tag: &str, d: D) -> Result<Node, D::Error> {
        variants!(tag, d,
            "section" => Section,
            "heading" => Heading,
            "paragraph" => Paragraph,
            "list" => List,
            "list_item" => ListItem,
            "block_quote" => BlockQuote,
            "code_block" => CodeBlock,
            "table" => Table,
            "table_row" => TableRow,
            "table_cell" => TableCell,
            "thematic_break" => ThematicBreak,
            "raw" => Raw,
            "text" => Text,
            "emphasis" => Emphasis,
            "strong" => Strong,
            "subscript" => Subscript,
            "superscript" => Superscript,
            "inline_code" => InlineCode,
            "link" => Link,
            "image" => Image,
            "line_break" => LineBreak,
            "admonition" => Admonition,
            "definition_list" => DefinitionList,
            "definition_term" => DefinitionTerm,
            "definition_description" => DefinitionDescription,
            "footnote_reference" => FootnoteReference,
            "footnote_definition" => FootnoteDefinition,
            "math" => Math,
            "figure" => Figure,
            "caption" => Caption,
            "anchor" => Anchor,
            "pending_reference" => PendingReference,
            "object_target" => ObjectTarget,
            "directive" => Directive,
            "role" => Role,
            "custom" => Custom,
        )
    }

    /// A map key, without allocating when it is `type`.
    enum Key {
        Type,
        Other(String),
    }

    impl<'de> Deserialize<'de> for Key {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            struct KeyVisitor;
            impl Visitor<'_> for KeyVisitor {
                type Value = Key;
                fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                    f.write_str("a field name")
                }
                fn visit_str<E: de::Error>(self, v: &str) -> Result<Key, E> {
                    Ok(if v == "type" {
                        Key::Type
                    } else {
                        Key::Other(v.to_owned())
                    })
                }
            }
            d.deserialize_str(KeyVisitor)
        }
    }

    /// A node's `type`, borrowed from the input when possible.
    struct Tag<'de>(std::borrow::Cow<'de, str>);

    impl<'de> Deserialize<'de> for Tag<'de> {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            struct TagVisitor;
            impl<'de> Visitor<'de> for TagVisitor {
                type Value = Tag<'de>;
                fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                    f.write_str("a node type")
                }
                fn visit_borrowed_str<E: de::Error>(self, v: &'de str) -> Result<Tag<'de>, E> {
                    Ok(Tag(v.into()))
                }
                fn visit_str<E: de::Error>(self, v: &str) -> Result<Tag<'de>, E> {
                    Ok(Tag(v.to_owned().into()))
                }
            }
            d.deserialize_str(TagVisitor)
        }
    }

    struct NodeVisitor;

    impl<'de> Visitor<'de> for NodeVisitor {
        type Value = Node;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a document node: a map with a `type` field")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Node, A::Error> {
            let first = match map.next_key::<Key>()? {
                None => return Err(de::Error::missing_field("type")),
                Some(Key::Type) => {
                    let Tag(tag) = map.next_value()?;
                    return variant(&tag, MapAccessDeserializer::new(map));
                }
                Some(Key::Other(key)) => key,
            };
            // Slow path: buffer the whole map, then find the tag.
            let mut fields = serde_json::Map::new();
            fields.insert(first, map.next_value()?);
            while let Some((key, value)) = map.next_entry::<String, Value>()? {
                fields.insert(key, value);
            }
            let tag = match fields.remove("type") {
                Some(Value::String(tag)) => tag,
                Some(_) => return Err(de::Error::custom("`type` must be a string")),
                None => return Err(de::Error::missing_field("type")),
            };
            variant(&tag, Value::Object(fields)).map_err(de::Error::custom)
        }
    }

    impl<'de> Deserialize<'de> for Node {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            d.deserialize_map(NodeVisitor)
        }
    }
}

/// Defines a node struct with an optional `span` plus the given fields, and
/// a `From` conversion into [`Node`].
macro_rules! node_struct {
    (
        $(#[$meta:meta])*
        $name:ident {
            $( $(#[$fmeta:meta])* $field:ident : $ty:ty ),* $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
        #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
        pub struct $name {
            /// Where this node came from in the source, if known.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub span: Option<Span>,
            $( $(#[$fmeta])* pub $field: $ty, )*
        }

        impl From<$name> for Node {
            fn from(n: $name) -> Self {
                Node::$name(n)
            }
        }
    };
}

node_struct! {
    /// See [`Node::Section`].
    Section {
        /// Anchor identifier for linking to the section. Set by the parser
        /// if the author gave one; otherwise the host derives one from the
        /// title.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        /// Content of the section.
        #[serde(default)]
        children: Vec<Node>,
    }
}

node_struct! {
    /// See [`Node::Heading`].
    Heading {
        /// Heading level, from 1 (top) to 6. For a section title this is
        /// the level as written, which may skip levels; the nesting of
        /// sections is the structure.
        level: u8,
        /// Anchor identifier, only for headings that are not a section's
        /// title (a section's anchor is [`Section::id`]).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        /// Inline content.
        #[serde(default)]
        children: Vec<Node>,
    }
}

node_struct! {
    /// See [`Node::Paragraph`].
    Paragraph {
        /// Inline content.
        #[serde(default)]
        children: Vec<Node>,
    }
}

node_struct! {
    /// See [`Node::List`].
    List {
        /// Whether items are numbered.
        #[serde(default)]
        ordered: bool,
        /// Number of the first item of an ordered list, if not 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        start: Option<u64>,
        /// The list's items.
        #[serde(default)]
        children: Vec<Node>,
    }
}

node_struct! {
    /// See [`Node::ListItem`].
    ListItem {
        /// For task list items, whether the box is checked.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        checked: Option<bool>,
        /// Content of the item.
        #[serde(default)]
        children: Vec<Node>,
    }
}

node_struct! {
    /// See [`Node::BlockQuote`].
    BlockQuote {
        /// Quoted content.
        #[serde(default)]
        children: Vec<Node>,
    }
}

node_struct! {
    /// See [`Node::CodeBlock`].
    CodeBlock {
        /// Language name, e.g. `"rust"`, if given.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        language: Option<String>,
        /// Anything after the language on a Markdown fence's info line.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        info: Option<String>,
        /// The code itself.
        value: String,
        /// The code again, as inline content, if it has more than text in
        /// it: links on the types of a signature, say. `value` stays for
        /// those who want only the code, to highlight or search it: to
        /// change it, change or clear this too.
        ///
        /// Its text ([`plain_text`], so line breaks are in [`Text`]) is
        /// `value`, unless a reference in it got other text when it was
        /// resolved. To keep that from happening, give the reference its
        /// text and make it [explicit](PendingReference::explicit). A
        /// renderer that can puts the links into the highlighted code if
        /// the two texts are the same, and else shows this as it is.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        children: Vec<Node>,
    }
}

node_struct! {
    /// See [`Node::Table`].
    Table {
        /// Alignment of each column.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        align: Vec<Align>,
        /// The table's rows.
        #[serde(default)]
        children: Vec<Node>,
    }
}

node_struct! {
    /// See [`Node::TableRow`].
    TableRow {
        /// Whether this is a header row.
        #[serde(default)]
        header: bool,
        /// The row's cells.
        #[serde(default)]
        children: Vec<Node>,
    }
}

node_struct! {
    /// See [`Node::TableCell`].
    TableCell {
        /// How many columns the cell spans, if more than one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        colspan: Option<u32>,
        /// How many rows the cell spans, if more than one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rowspan: Option<u32>,
        /// Whether this is a header cell outside a header row, e.g. one of
        /// a stub column.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        header: bool,
        /// Content of the cell.
        #[serde(default)]
        children: Vec<Node>,
    }
}

node_struct! {
    /// See [`Node::ThematicBreak`].
    ThematicBreak {}
}

node_struct! {
    /// See [`Node::Raw`].
    Raw {
        /// Output format the content is meant for, e.g. `"html"`.
        format: String,
        /// The verbatim content.
        value: String,
    }
}

node_struct! {
    /// See [`Node::Text`].
    Text {
        /// The text.
        value: String,
    }
}

node_struct! {
    /// See [`Node::Emphasis`].
    Emphasis {
        /// Emphasized content.
        #[serde(default)]
        children: Vec<Node>,
    }
}

node_struct! {
    /// See [`Node::Strong`].
    Strong {
        /// Strongly emphasized content.
        #[serde(default)]
        children: Vec<Node>,
    }
}

node_struct! {
    /// See [`Node::Subscript`].
    Subscript {
        /// Content.
        #[serde(default)]
        children: Vec<Node>,
    }
}

node_struct! {
    /// See [`Node::Superscript`].
    Superscript {
        /// Content.
        #[serde(default)]
        children: Vec<Node>,
    }
}

node_struct! {
    /// See [`Node::InlineCode`].
    InlineCode {
        /// The code.
        value: String,
    }
}

node_struct! {
    /// See [`Node::Link`].
    Link {
        /// Link target.
        url: String,
        /// Link title (often shown as a tooltip).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        /// Where the link points inside the site, if it is a
        /// cross-reference. Renderers prefer it over `url`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<LinkTarget>,
        /// Link text.
        #[serde(default)]
        children: Vec<Node>,
    }
}

/// The site-internal destination of a [`Link`].
///
/// A resolved target names a document, an anchor, or both (an anchor alone
/// means the linking document). An unresolved one has only a `label`, to be
/// looked up among the anchors of every document, e.g. by a transformer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct LinkTarget {
    /// Source path of the target document, relative to the source
    /// directory with `/` separators.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document: Option<String>,
    /// Anchor id within the target document.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<String>,
    /// A label naming the target, not yet resolved to a document and
    /// anchor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// An external destination, e.g. an object documented on another
    /// site. Renderers use it as the link's location.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

node_struct! {
    /// See [`Node::Image`].
    Image {
        /// Image location.
        url: String,
        /// Alternative text.
        #[serde(default)]
        alt: String,
        /// Image title (often shown as a tooltip).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        /// Width, a CSS length (`200px`, `50%`, `3em`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width: Option<String>,
        /// Height, a CSS length.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        height: Option<String>,
        /// Alignment: floated or centered (`left`, `center`, `right`), or
        /// vertical within its line (`top`, `middle`, `bottom`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        align: Option<ImageAlign>,
    }
}

node_struct! {
    /// See [`Node::LineBreak`].
    LineBreak {}
}

node_struct! {
    /// See [`Node::Admonition`].
    Admonition {
        /// What kind of callout, e.g. `"note"`, `"tip"`, `"warning"`.
        kind: String,
        /// A title replacing the kind's default one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        /// Whether a reader can fold it, and how it starts. None: it does
        /// not fold. A renderer that cannot fold shows the content.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        collapsible: Option<Collapsible>,
        /// Content.
        #[serde(default)]
        children: Vec<Node>,
    }
}

/// How an [`Admonition`] that folds starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Collapsible {
    /// Its content is shown.
    Open,
    /// Only its title is shown.
    Closed,
}

impl Collapsible {
    /// What a directive's option `:collapsible:` says: open for `open` (in
    /// any case, spaces around it ignored), closed for any other value and
    /// for none.
    pub fn from_option(value: Option<&str>) -> Self {
        match value {
            Some(v) if v.trim().eq_ignore_ascii_case("open") => Self::Open,
            _ => Self::Closed,
        }
    }
}

node_struct! {
    /// See [`Node::DefinitionList`].
    DefinitionList {
        /// Terms and descriptions, in order.
        #[serde(default)]
        children: Vec<Node>,
    }
}

node_struct! {
    /// See [`Node::DefinitionTerm`].
    DefinitionTerm {
        /// Inline content.
        #[serde(default)]
        children: Vec<Node>,
    }
}

node_struct! {
    /// See [`Node::DefinitionDescription`].
    DefinitionDescription {
        /// Content.
        #[serde(default)]
        children: Vec<Node>,
    }
}

node_struct! {
    /// See [`Node::FootnoteReference`].
    FootnoteReference {
        /// The footnote's label, e.g. `"1"` or `"note"`.
        label: String,
    }
}

node_struct! {
    /// See [`Node::FootnoteDefinition`].
    FootnoteDefinition {
        /// The label references use.
        label: String,
        /// Content.
        #[serde(default)]
        children: Vec<Node>,
    }
}

node_struct! {
    /// See [`Node::Math`].
    Math {
        /// The formula, e.g. in TeX notation.
        value: String,
        /// Whether it is set on its own line rather than inline.
        #[serde(default)]
        display: bool,
    }
}

node_struct! {
    /// See [`Node::Figure`].
    Figure {
        /// Anchor identifier, e.g. for linking to the figure.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        /// Width, a CSS length (`60%`, `300px`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width: Option<String>,
        /// Horizontal alignment.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        align: Option<Align>,
        /// Content, then an optional caption.
        #[serde(default)]
        children: Vec<Node>,
    }
}

node_struct! {
    /// See [`Node::Caption`].
    Caption {
        /// Content.
        #[serde(default)]
        children: Vec<Node>,
    }
}

node_struct! {
    /// See [`Node::Anchor`].
    Anchor {
        /// The anchor identifier.
        id: String,
    }
}

node_struct! {
    /// See [`Node::PendingReference`].
    PendingReference {
        /// The domain: `py`, `cpp`, `js`, ..., or `std` for labels, terms
        /// and documents.
        domain: String,
        /// The role without its domain: `func`, `class`, `ref`, `doc`, ...
        role: String,
        /// The target as written, title split off, `~` and a leading `.`
        /// removed.
        target: String,
        /// The qualified scope it was written in (module, class), innermost
        /// last, for scoped lookups.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        scope: Vec<String>,
        /// Whether the author gave a title. If not, a resolver may replace
        /// `children` with a better one.
        #[serde(default, skip_serializing_if = "is_false")]
        explicit: bool,
        /// Whether it may well have no target (a type in a signature, which
        /// need not be documented anywhere): if none is found, nothing is
        /// reported, and it shows its children, or its `target` if it has
        /// none.
        #[serde(default, skip_serializing_if = "is_false")]
        optional: bool,
        /// Domain-specific extras.
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        attrs: BTreeMap<String, Value>,
        /// What to show, resolved or not.
        #[serde(default)]
        children: Vec<Node>,
    }
}

node_struct! {
    /// See [`Node::ObjectTarget`].
    ObjectTarget {
        /// The anchor identifier, as [`Anchor::id`].
        id: String,
        /// The domain: `py`, `cpp`, `std`, ...
        domain: String,
        /// The object type as inventories name it: `function`, `class`,
        /// `label`, `term`, ...
        kind: String,
        /// The fully qualified name, e.g. `os.path.join`.
        name: String,
        /// A display name, if it differs from `name` (a section's title,
        /// say).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        display: Option<String>,
    }
}

fn is_false(value: &bool) -> bool {
    !value
}

node_struct! {
    /// See [`Node::Directive`].
    Directive {
        /// The directive's name, e.g. `"note"` or `"py:function"`.
        /// Selected as `"directive:<name>"`.
        name: String,
        /// The text after the name on the directive's first line, if any.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        argument: Option<String>,
        /// The directive's options: `true` for a flag, otherwise the
        /// option's text.
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        options: BTreeMap<String, Value>,
        /// The directive's body as written, if any.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        content: Option<String>,
        /// The body parsed as nodes, for directives whose body is
        /// markup.
        #[serde(default)]
        children: Vec<Node>,
    }
}

node_struct! {
    /// See [`Node::Role`].
    Role {
        /// The role's name, e.g. `"py:func"`. Selected as
        /// `"role:<name>"`.
        name: String,
        /// The role's text as written, e.g. `os.path.join` in
        /// `` :py:func:`os.path.join` ``.
        text: String,
        /// The text parsed as inline nodes.
        #[serde(default)]
        children: Vec<Node>,
    }
}

node_struct! {
    /// See [`Node::Custom`].
    Custom {
        /// The plugin-defined kind, e.g. `"mermaid"`. Selected as
        /// `"custom:<kind>"`.
        kind: String,
        /// Arbitrary attributes.
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        attrs: BTreeMap<String, Value>,
        /// Child nodes, if any.
        #[serde(default)]
        children: Vec<Node>,
    }
}

/// Alignment of an [`Image`]: floated or centered, or vertical within
/// its line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ImageAlign {
    /// Floated left.
    Left,
    /// Centered on its own.
    Center,
    /// Floated right.
    Right,
    /// Its top at the top of the line.
    Top,
    /// Its middle at the middle of the line.
    Middle,
    /// Its bottom at the bottom of the line.
    Bottom,
}

/// Horizontal alignment of a table column (or a figure).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Align {
    /// No alignment specified.
    #[default]
    None,
    /// Left-aligned.
    Left,
    /// Centered.
    Center,
    /// Right-aligned.
    Right,
}

/// Shorthand for a [`Text`] node.
pub fn text(value: impl Into<String>) -> Node {
    Text {
        span: None,
        value: value.into(),
    }
    .into()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]
    use super::*;
    use serde_json::json;

    fn sample() -> Document {
        let mut doc = Document::new("guide/intro.md");
        doc.metadata.insert("title".into(), json!("Intro"));
        doc.children = vec![
            Heading {
                span: Some(Span::new(0, 8)),
                level: 1,
                id: Some("intro".into()),
                children: vec![text("Intro")],
            }
            .into(),
            Paragraph {
                span: None,
                children: vec![
                    text("See "),
                    Link {
                        url: "https://example.com".into(),
                        children: vec![text("here")],
                        ..Link::default()
                    }
                    .into(),
                ],
            }
            .into(),
            Custom {
                kind: "mermaid".into(),
                attrs: BTreeMap::from([("source".into(), json!("graph TD; A-->B"))]),
                ..Custom::default()
            }
            .into(),
        ];
        doc
    }

    #[test]
    fn pending_reference_round_trips() {
        let node: Node = PendingReference {
            domain: "py".into(),
            role: "func".into(),
            target: "os.path.join".into(),
            scope: vec!["os".into()],
            children: vec![text("join()")],
            ..PendingReference::default()
        }
        .into();
        let json = serde_json::to_value(&node).unwrap();
        assert_eq!(json["type"], "pending_reference");
        assert_eq!(json["scope"], json!(["os"]));
        assert!(json.get("explicit").is_none());
        assert!(json.get("attrs").is_none());
        assert_eq!(node.kind(), "pending_reference");
        assert_eq!(serde_json::from_value::<Node>(json).unwrap(), node);
        assert_eq!(node.descendants().count(), 2);
    }

    #[test]
    fn optional_reference_round_trips() {
        let node: Node = PendingReference {
            target: "geo::Id".into(),
            optional: true,
            ..PendingReference::default()
        }
        .into();
        let json = serde_json::to_value(&node).unwrap();
        assert_eq!(json["optional"], json!(true));
        assert_eq!(serde_json::from_value::<Node>(json).unwrap(), node);
        let required = serde_json::to_value(Node::from(PendingReference::default())).unwrap();
        assert!(required.get("optional").is_none());
    }

    #[test]
    fn code_with_links() {
        let link: Node = Link {
            url: "#Id".into(),
            children: vec![text("Id")],
            ..Link::default()
        }
        .into();
        let mut node: Node = CodeBlock {
            value: "Id make();".into(),
            children: vec![link, text(" make();")],
            ..CodeBlock::default()
        }
        .into();
        let json = serde_json::to_value(&node).unwrap();
        assert_eq!(json["value"], "Id make();");
        assert_eq!(json["children"][0]["type"], "link");
        assert_eq!(serde_json::from_value::<Node>(json).unwrap(), node);
        assert_eq!(node.descendants().count(), 4);
        assert_eq!(node.children_mut().unwrap().len(), 2);
        // Code blocks have no part in a title or the like, with links too.
        assert_eq!(plain_text(&[node]), "");
        // One without links is written as it was.
        let plain: Node = CodeBlock {
            value: "a".into(),
            ..CodeBlock::default()
        }
        .into();
        assert_eq!(
            serde_json::to_value(&plain).unwrap(),
            json!({"type": "code_block", "value": "a"})
        );
    }

    #[test]
    fn object_target_round_trips() {
        let node: Node = ObjectTarget {
            id: "os-path-join".into(),
            domain: "py".into(),
            kind: "function".into(),
            name: "os.path.join".into(),
            ..ObjectTarget::default()
        }
        .into();
        let json = serde_json::to_value(&node).unwrap();
        assert_eq!(json["type"], "object_target");
        assert!(json.get("display").is_none());
        assert_eq!(node.kind(), "object_target");
        assert!(node.children().is_empty());
        assert_eq!(serde_json::from_value::<Node>(json).unwrap(), node);
    }

    #[test]
    fn collapsible_is_optional_on_the_wire() {
        let plain: Node = Admonition {
            kind: "note".into(),
            ..Admonition::default()
        }
        .into();
        let json = serde_json::to_value(&plain).unwrap();
        assert!(json.get("collapsible").is_none());
        assert_eq!(serde_json::from_value::<Node>(json).unwrap(), plain);
        for (value, text) in [(Collapsible::Open, "open"), (Collapsible::Closed, "closed")] {
            let node: Node = Admonition {
                kind: "note".into(),
                collapsible: Some(value),
                ..Admonition::default()
            }
            .into();
            let json = serde_json::to_value(&node).unwrap();
            assert_eq!(json["collapsible"], text);
            assert_eq!(serde_json::from_value::<Node>(json).unwrap(), node);
        }
    }

    #[test]
    fn collapsible_from_option_is_open_only_for_open() {
        for value in ["open", " Open ", "OPEN"] {
            assert_eq!(
                Collapsible::from_option(Some(value)),
                Collapsible::Open,
                "{value:?}"
            );
        }
        for value in [None, Some(""), Some("closed"), Some("yes"), Some("opened")] {
            assert_eq!(
                Collapsible::from_option(value),
                Collapsible::Closed,
                "{value:?}"
            );
        }
    }

    #[test]
    fn anchor_id_covers_anchors_and_object_targets() {
        let anchor: Node = Anchor {
            id: "a".into(),
            ..Anchor::default()
        }
        .into();
        let object: Node = ObjectTarget {
            id: "b".into(),
            ..ObjectTarget::default()
        }
        .into();
        assert_eq!(anchor.anchor_id(), Some("a"));
        assert_eq!(object.anchor_id(), Some("b"));
        assert_eq!(text("c").anchor_id(), None);
    }

    #[test]
    fn nodes_are_tagged_by_type_and_omit_empty_fields() {
        let heading = &sample().children[0];
        assert_eq!(
            serde_json::to_value(heading).unwrap(),
            json!({
                "type": "heading",
                "span": {"start": 0, "end": 8},
                "level": 1,
                "id": "intro",
                "children": [{"type": "text", "value": "Intro"}],
            })
        );
    }

    #[test]
    fn json_round_trip() {
        let doc = sample();
        let json = serde_json::to_string(&doc).unwrap();
        assert_eq!(serde_json::from_str::<Document>(&json).unwrap(), doc);
    }

    #[test]
    fn missing_optional_fields_and_unknown_fields_are_accepted() {
        let node: Node = serde_json::from_value(json!({
            "type": "paragraph",
            "added_in_a_later_version": true,
        }))
        .unwrap();
        assert_eq!(node, Paragraph::default().into());
    }

    #[test]
    fn directive_and_role_round_trip() {
        let doc = Document {
            children: vec![
                Directive {
                    name: "note".into(),
                    argument: Some("Title".into()),
                    ..Default::default()
                }
                .into(),
                Paragraph {
                    children: vec![
                        Role {
                            name: "py:func".into(),
                            text: "f".into(),
                            children: vec![text("f")],
                            ..Default::default()
                        }
                        .into(),
                    ],
                    ..Default::default()
                }
                .into(),
            ],
            ..Document::new("a.md")
        };
        let json = serde_json::to_value(&doc).unwrap();
        assert_eq!(json["children"][0]["type"], "directive");
        assert!(json["children"][0].get("options").is_none());
        assert!(json["children"][0].get("content").is_none());
        assert_eq!(json["children"][1]["children"][0]["type"], "role");
        assert_eq!(serde_json::from_value::<Document>(json).unwrap(), doc);
    }

    #[test]
    fn syntax_kinds_carry_their_name() {
        let directive: Node = Directive {
            name: "note".into(),
            ..Default::default()
        }
        .into();
        let role: Node = Role {
            name: "py:func".into(),
            ..Default::default()
        }
        .into();
        assert_eq!(directive.kind(), "directive:note");
        assert_eq!(role.kind(), "role:py:func");
    }

    #[test]
    fn link_target_url_round_trips() {
        let target = LinkTarget {
            url: Some("https://docs.python.org/3/library/os.html".into()),
            ..LinkTarget::default()
        };
        let json = serde_json::to_value(&target).unwrap();
        assert_eq!(
            json,
            json!({"url": "https://docs.python.org/3/library/os.html"})
        );
        assert_eq!(serde_json::from_value::<LinkTarget>(json).unwrap(), target);
        assert!(
            serde_json::to_value(LinkTarget::default())
                .unwrap()
                .get("url")
                .is_none()
        );
    }

    #[test]
    fn kind_matches_the_type_tag() {
        let syntax: Vec<Node> = vec![
            Directive {
                name: "note".into(),
                ..Default::default()
            }
            .into(),
            Role {
                name: "py:func".into(),
                ..Default::default()
            }
            .into(),
        ];
        let doc = sample();
        for node in doc.descendants().chain(syntax.iter()) {
            let kind = node.kind();
            match node {
                Node::Custom(c) => assert_eq!(kind, format!("custom:{}", c.kind)),
                Node::Directive(_) | Node::Role(_) => {
                    let tag = serde_json::to_value(node).unwrap()["type"].clone();
                    let (prefix, name) = kind.split_once(':').unwrap();
                    assert_eq!(json!(prefix), tag);
                    assert!(!name.is_empty());
                }
                _ => {
                    let tag = serde_json::to_value(node).unwrap()["type"].clone();
                    assert_eq!(json!(kind), tag);
                }
            }
        }
    }

    #[test]
    fn titles_and_plain_text() {
        let mut doc = sample();
        assert_eq!(doc.title().as_deref(), Some("Intro"));
        doc.metadata.clear();
        doc.children[0] = Heading {
            level: 1,
            children: vec![
                text("A "),
                InlineCode {
                    value: "b".into(),
                    ..InlineCode::default()
                }
                .into(),
                Image {
                    alt: " c".into(),
                    ..Image::default()
                }
                .into(),
            ],
            ..Heading::default()
        }
        .into();
        assert_eq!(doc.title().as_deref(), Some("A b c"));
        assert_eq!(Document::new("x.md").title(), None);
    }

    #[test]
    fn defaults_are_omitted() {
        let nodes: Vec<Node> = vec![
            TableCell::default().into(),
            Image::default().into(),
            Figure::default().into(),
        ];
        assert_eq!(
            serde_json::to_value(&nodes).unwrap(),
            json!([
                {"type": "table_cell", "children": []},
                {"type": "image", "url": "", "alt": ""},
                {"type": "figure", "children": []},
            ])
        );
    }

    #[test]
    fn spans_and_sizes_round_trip() {
        for value in [
            json!({"type": "table_cell", "colspan": 2, "rowspan": 3, "header": true, "children": []}),
            json!({"type": "image", "url": "a.png", "alt": "", "width": "200px", "height": "50%", "align": "middle"}),
            json!({"type": "figure", "width": "60%", "align": "center", "children": []}),
        ] {
            let node: Node = serde_json::from_value(value.clone()).unwrap();
            assert_eq!(serde_json::to_value(&node).unwrap(), value);
        }
        let cell: Node =
            serde_json::from_value(json!({"type": "table_cell", "children": []})).unwrap();
        let Node::TableCell(cell) = cell else {
            panic!("not a cell")
        };
        assert_eq!(
            (cell.colspan, cell.rowspan, cell.header),
            (None, None, false)
        );
    }

    #[test]
    fn sub_and_superscript() {
        for kind in ["subscript", "superscript"] {
            let node: Node = serde_json::from_value(
                json!({"type": kind, "children": [{"type": "text", "value": "2"}]}),
            )
            .unwrap();
            assert_eq!(node.kind(), kind);
            assert_eq!(plain_text(std::slice::from_ref(&node)), "2");
            assert_eq!(serde_json::to_value(&node).unwrap()["type"], json!(kind));
        }
    }

    #[test]
    fn nodes_decode_whatever_the_key_order() {
        let tag_first =
            json!({"type": "heading", "level": 2, "children": [{"type": "text", "value": "A"}]});
        let tag_last =
            json!({"level": 2, "children": [{"value": "A", "type": "text"}], "type": "heading"});
        let a: Node = serde_json::from_value(tag_first).unwrap();
        let b: Node = serde_json::from_value(tag_last).unwrap();
        assert_eq!(a, b);
        assert_eq!(a.kind(), "heading");
        let bad = serde_json::from_value::<Node>(json!({"type": "nope"})).unwrap_err();
        assert!(bad.to_string().contains("unknown variant `nope`"), "{bad}");
        let missing = serde_json::from_value::<Node>(json!({"level": 1})).unwrap_err();
        assert!(missing.to_string().contains("type"), "{missing}");
    }

    #[test]
    fn descendants_are_depth_first() {
        let kinds: Vec<_> = sample().descendants().map(|n| n.kind()).collect();
        assert_eq!(
            kinds,
            [
                "heading",
                "text",
                "paragraph",
                "text",
                "link",
                "text",
                "custom:mermaid"
            ]
        );
    }

    #[test]
    fn spans_in_other_files() {
        let mut doc = Document::new("index.md");
        let geo = doc.add_source("/p/src/geo.py");
        let other = doc.add_source("/p/src/other.py");
        assert_eq!((geo, other), (0, 1));
        // Named once.
        assert_eq!(doc.add_source("/p/src/geo.py"), geo);
        let own = Span::new(1, 2);
        assert_eq!(doc.source_of(own), Some("index.md"));
        assert_eq!(doc.source_of(own.in_source(other)), Some("/p/src/other.py"));
        assert_eq!(doc.source_of(own.in_source(9)), None);
        // The document's own spans are written as they were.
        let json = |span: Span| serde_json::to_value(span).unwrap();
        assert_eq!(json(own), json!({"start": 1, "end": 2}));
        let there = json!({"start": 1, "end": 2, "source": 1});
        assert_eq!(json(own.in_source(other)), there);
        assert_eq!(
            serde_json::from_value::<Span>(there).unwrap(),
            own.in_source(other)
        );
        let doc = serde_json::to_value(&doc).unwrap();
        assert_eq!(doc["sources"], json!(["/p/src/geo.py", "/p/src/other.py"]));
        let plain = serde_json::to_value(Document::new("a.md")).unwrap();
        assert_eq!(plain, json!({"source": "a.md", "children": []}));
    }
}
