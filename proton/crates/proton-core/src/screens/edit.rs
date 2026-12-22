//! Changing the screens: one more, one less, or a role taken off one.

use super::{Kind, Screen, Screens};

/// What a role must be allowed to open the screen.
pub fn needs(kind: Kind) -> &'static str {
    match kind {
        Kind::List | Kind::Detail => "read",
        Kind::Create => "create",
        Kind::Edit => "update",
    }
}

impl Screen {
    /// Take a role off, and what only it had.
    pub(super) fn leave(&mut self, role: &str) {
        self.roles.retain(|r| r != role);
        for roles in self.only.values_mut().chain(self.actions.values_mut()) {
            roles.retain(|r| r != role);
        }
        self.actions.retain(|_, roles| !roles.is_empty());
        // Nobody left here sees these.
        let only = &self.only;
        self.fields
            .retain(|f| only.get(f).is_none_or(|roles| !roles.is_empty()));
        let all = self.roles.len();
        self.only
            .retain(|_, roles| !roles.is_empty() && roles.len() < all);
    }
}

impl Screens {
    /// Put a screen beside the others of its model.
    pub fn add(&mut self, s: Screen) {
        let last = self.screens.iter().rposition(|o| o.model == s.model);
        let at = last.map_or(self.screens.len(), |i| i + 1);
        self.screens.insert(at, s);
    }

    pub fn remove(&mut self, id: &str) {
        self.screens.retain(|s| s.id != id);
    }
}
