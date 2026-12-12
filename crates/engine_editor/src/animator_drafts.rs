//! The Inspector animator's unapplied state-machine edits, held in [`StudioState`].
//!
//! The animator edits the selected entity's `engine.animator` definition as a draft. Selecting
//! another entity parks an unapplied draft rather than dropping it, and selecting the entity
//! again brings it back. Save applies each draft through the undoable property command, one
//! undo step each; Discard drops them. Read them with [`StudioState::unsaved_drafts`].
use crate::StudioState;
use engine_core::animator::Definition;
use engine_scene::{SceneEntityId, drafts::UnsavedDraft};
use serde_json::Value;
use std::collections::BTreeMap;

/// Every animator draft Studio holds: the selected entity's and the parked ones.
#[derive(Default)]
pub struct AnimatorDrafts {
    /// The entity being edited and the applied definition its draft was taken from.
    selection: Option<(SceneEntityId, Value)>,
    draft: Definition,
    /// Unapplied edits of entities no longer selected, restored when they are selected again.
    parked: BTreeMap<SceneEntityId, Definition>,
}

impl AnimatorDrafts {
    /// Edit `id`'s animator, whose applied definition is `applied`. On selecting another
    /// entity, or when the applied definition changed under the draft, returns `Some(true)`:
    /// an unapplied draft of the previous entity is parked and `id`'s parked draft, if any,
    /// comes back. `None` when `applied` is not a valid definition.
    pub fn select(&mut self, id: SceneEntityId, applied: &Value) -> Option<bool> {
        if self
            .selection
            .as_ref()
            .is_some_and(|(old, def)| *old == id && def == applied)
        {
            return Some(false);
        }
        let def = serde_json::from_value(applied.clone()).ok()?;
        if let Some(previous) = self.selected_unsaved()
            && previous != id
        {
            self.parked
                .insert(previous, std::mem::take(&mut self.draft));
        }
        self.draft = self.parked.remove(&id).unwrap_or(def);
        self.selection = Some((id, applied.clone()));
        Some(true)
    }
    /// The selected entity's draft.
    #[must_use]
    pub fn draft(&self) -> &Definition {
        &self.draft
    }
    /// The selected entity's draft, to edit; edits stay unapplied until applied or saved.
    pub fn draft_mut(&mut self) -> &mut Definition {
        &mut self.draft
    }
    /// Forget `id`'s parked draft: its definition is being applied.
    pub fn forget(&mut self, id: SceneEntityId) {
        self.parked.remove(&id);
    }
    /// The selected entity, if its draft has edits not yet applied.
    fn selected_unsaved(&self) -> Option<SceneEntityId> {
        self.selection
            .as_ref()
            .filter(|(_, applied)| serde_json::to_value(&self.draft).ok().as_ref() != Some(applied))
            .map(|(id, _)| *id)
    }
    /// Entities whose animators have edits not yet applied, the selected one included.
    #[must_use]
    pub fn unsaved(&self) -> Vec<SceneEntityId> {
        let mut ids: Vec<_> = self.parked.keys().copied().collect();
        ids.extend(self.selected_unsaved());
        ids.sort_unstable();
        ids
    }
    /// Drop unapplied edits; the next draw reloads the applied definition.
    pub fn discard_unsaved(&mut self) {
        self.parked.clear();
        if self.selected_unsaved().is_some() {
            self.selection = None;
        }
    }
    /// What each unapplied animator draft holds, by entity.
    #[must_use]
    pub fn read_unsaved(&self) -> Vec<UnsavedDraft> {
        let read = |entity: SceneEntityId, def: &Definition| UnsavedDraft::Animator {
            entity: entity.0,
            definition: serde_json::to_value(def).unwrap_or(Value::Null),
        };
        let mut out: Vec<_> = self.parked.iter().map(|(id, d)| (*id, d)).collect();
        out.extend(self.selected_unsaved().map(|id| (id, &self.draft)));
        out.sort_unstable_by_key(|(id, _)| *id);
        out.into_iter().map(|(id, d)| read(id, d)).collect()
    }
}

/// Apply every unapplied animator draft through the undoable property command, one undo step
/// each, parked drafts first in entity order; stops at the first that fails.
pub(crate) fn save_unsaved(studio: &mut StudioState) -> Result<(), String> {
    while let Some((&id, def)) = studio.animator_drafts.parked.first_key_value() {
        let def = def.clone();
        apply_definition(studio, id, &def)?;
        studio.animator_drafts.parked.remove(&id);
    }
    let Some(id) = studio.animator_drafts.selected_unsaved() else {
        return Ok(());
    };
    let def = studio.animator_drafts.draft.clone();
    let value = apply_definition(studio, id, &def)?;
    studio.animator_drafts.selection = Some((id, value));
    Ok(())
}

/// Apply `def` to `id`'s animator through the undoable property command.
fn apply_definition(
    studio: &mut StudioState,
    id: SceneEntityId,
    def: &Definition,
) -> Result<Value, String> {
    def.validate()
        .map_err(|e| format!("animator on entity #{}: {e}", id.0))?;
    let value = serde_json::to_value(def).map_err(|e| e.to_string())?;
    studio
        .set_entity_property(id, "engine.animator", "definition", value.clone(), None)
        .map_err(|e| format!("animator on entity #{}: {e}", id.0))?;
    Ok(value)
}
