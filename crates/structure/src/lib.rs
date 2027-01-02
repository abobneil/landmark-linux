//! What a place contains and what can be done there.
//!
//! An app answers two questions: which place is this, and what happens when
//! the person chooses something in it. Everything else, such as moving
//! around, speaking, drawing and help, is done by the shell from the answers.
//! Nothing in this crate knows about sound, braille or pictures, so a new way
//! of presenting a place never needs a change in an app.

/// One place. The person is always in exactly one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub name: String,
    pub content: Content,
}

/// A place is a list, a document or a form. There is no fourth kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Content {
    /// Things to choose from.
    List(Vec<Item>),
    /// Text to read, as paragraphs.
    Document(Vec<String>),
    /// Things to fill in or answer.
    Form(Vec<Field>),
}

/// Something in a list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// Names the item to the app. Never presented to the person.
    pub id: String,
    pub name: String,
    /// What Enter does here, as a command: "open Notes".
    pub enter: String,
}

/// One part of a form.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    /// Names the field to the app. Never presented to the person.
    pub id: String,
    pub label: String,
    pub control: Control,
}

/// How a field is filled in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Control {
    /// An answer that Enter gives. In a question, put the answer that changes
    /// nothing first, because that is where the person starts.
    Answer {
        /// What Enter does here, as a command: "shut down the computer".
        enter: String,
    },
}

impl Content {
    /// How many things the person can move between.
    pub fn len(&self) -> usize {
        match self {
            Self::List(items) => items.len(),
            Self::Document(paragraphs) => paragraphs.len(),
            Self::Form(fields) => fields.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The words of the thing at `index`.
    pub fn name(&self, index: usize) -> Option<&str> {
        match self {
            Self::List(items) => items.get(index).map(|item| item.name.as_str()),
            Self::Document(paragraphs) => paragraphs.get(index).map(String::as_str),
            Self::Form(fields) => fields.get(index).map(|field| field.label.as_str()),
        }
    }

    /// The id of the thing at `index`, if it is something to choose.
    pub fn id(&self, index: usize) -> Option<&str> {
        match self {
            Self::List(items) => items.get(index).map(|item| item.id.as_str()),
            Self::Document(_) => None,
            Self::Form(fields) => fields.get(index).map(|field| field.id.as_str()),
        }
    }

    /// What Enter does at `index`.
    pub fn enter(&self, index: usize) -> Option<&str> {
        match self {
            Self::List(items) => items.get(index).map(|item| item.enter.as_str()),
            Self::Document(_) => None,
            Self::Form(fields) => fields.get(index).map(|field| match &field.control {
                Control::Answer { enter } => enter.as_str(),
            }),
        }
    }
}

/// What the shell does after the person chose something.
pub enum Next {
    /// Go into another place. Escape comes back to this one.
    Open(Box<dyn App>),
    /// Let the person change the setting they chose. Its value is part of the
    /// name of the item.
    Change,
    /// Carry out the command of the shell with this name, in the place where
    /// the person was before they came to Help.
    Command(String),
    /// Leave this place.
    Back,
    /// Turn the computer off.
    ShutDown,
}

/// Something the person can be in.
pub trait App {
    /// The place as it is now. Asked again after every key press.
    fn place(&self) -> Place;

    /// The person pressed Enter on the item or field with this id.
    fn choose(&mut self, id: &str) -> Next;

    /// For a list that shows only what fits the text typed so far: that text.
    fn typed(&self) -> Option<&str> {
        None
    }

    /// The person typed this in such a list.
    fn type_character(&mut self, _character: char) {}

    /// Takes the last character away and answers with it.
    fn erase(&mut self) -> Option<char> {
        None
    }
}
