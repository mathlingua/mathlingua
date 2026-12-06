use super::{Event, Level, Scope};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorMode {
    #[default]
    Auto,
    Always,
    Never,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventFilter {
    scopes: Vec<Scope>,
    levels: Vec<Level>,
    include_markers: bool,
}

impl Default for EventFilter {
    fn default() -> Self {
        Self {
            scopes: vec![Scope::User],
            levels: Level::all().to_vec(),
            include_markers: false,
        }
    }
}

impl EventFilter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_scopes(mut self, scopes: Vec<Scope>) -> Self {
        self.scopes = scopes;
        self
    }

    pub fn with_levels(mut self, levels: Vec<Level>) -> Self {
        self.levels = levels;
        self
    }

    pub fn include_markers(mut self, include_markers: bool) -> Self {
        self.include_markers = include_markers;
        self
    }

    pub(crate) fn matches(&self, event: &Event) -> bool {
        match event {
            Event::Message(message) => {
                self.scopes.contains(&message.scope) && self.levels.contains(&message.level)
            }
            Event::Marker(_) => self.include_markers,
        }
    }
}
