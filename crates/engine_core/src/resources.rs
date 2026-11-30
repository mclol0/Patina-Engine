//! Type-indexed singleton resource container.

use std::any::{Any, TypeId};
use std::collections::HashMap;

use crate::events::Events;

/// Stores unique typed resources (`Time`, `AssetServer`, `Input`, `ActionMap`, etc.)
/// keyed by `TypeId`. Also used for `RenderWorld` and `RenderResources` so simulation
/// and rendering domains stay cleanly separated.
#[derive(Default)]
pub struct Resources {
    map: HashMap<TypeId, Box<dyn Any + Send + Sync>>,
}

impl Resources {
    /// Creates an empty `Resources` store.
    pub fn new() -> Self {
        Self {
            map: HashMap::new(),
        }
    }

    /// Inserts a resource of type `R`, replacing and returning any previous instance.
    pub fn insert<R: Send + Sync + 'static>(&mut self, resource: R) -> Option<R> {
        self.map
            .insert(TypeId::of::<R>(), Box::new(resource))
            .and_then(|old| old.downcast::<R>().ok().map(|b| *b))
    }

    /// Ensures a resource of type `R` exists using `Default`, returning `&mut R`.
    pub fn get_or_insert_default<R: Default + Send + Sync + 'static>(&mut self) -> &mut R {
        self.get_or_insert_with(R::default)
    }

    /// Ensures a resource of type `R` exists using `init`, returning `&mut R`.
    pub fn get_or_insert_with<R: Send + Sync + 'static>(
        &mut self,
        init: impl FnOnce() -> R,
    ) -> &mut R {
        self.map
            .entry(TypeId::of::<R>())
            .or_insert_with(|| Box::new(init()))
            .downcast_mut::<R>()
            .expect("TypeId mismatch in Resources")
    }

    /// Returns a shared reference to resource `R` if present.
    #[inline]
    pub fn get<R: Send + Sync + 'static>(&self) -> Option<&R> {
        self.map
            .get(&TypeId::of::<R>())
            .and_then(|b| b.downcast_ref::<R>())
    }

    /// Returns an exclusive reference to resource `R` if present.
    #[inline]
    pub fn get_mut<R: Send + Sync + 'static>(&mut self) -> Option<&mut R> {
        self.map
            .get_mut(&TypeId::of::<R>())
            .and_then(|b| b.downcast_mut::<R>())
    }

    /// Removes and returns resource `R` if present.
    pub fn remove<R: Send + Sync + 'static>(&mut self) -> Option<R> {
        self.map
            .remove(&TypeId::of::<R>())
            .and_then(|b| b.downcast::<R>().ok().map(|b| *b))
    }

    /// Returns `true` if a resource of type `R` is stored.
    #[inline]
    pub fn contains<R: Send + Sync + 'static>(&self) -> bool {
        self.map.contains_key(&TypeId::of::<R>())
    }

    /// Clears all stored entries (useful for resetting per-frame `RenderWorld` scratch data).
    pub fn clear(&mut self) {
        self.map.clear();
    }

    /// Convenience helper: sends an event `E` into `Events<E>` (auto-initializing the bus if needed).
    pub fn send_event<E: Send + Sync + 'static>(&mut self, event: E) {
        self.get_or_insert_default::<Events<E>>().send(event);
    }

    /// Convenience helper: borrows `Events<E>` immutably if registered.
    pub fn events<E: Send + Sync + 'static>(&self) -> Option<&Events<E>> {
        self.get::<Events<E>>()
    }

    /// Convenience helper: borrows `Events<E>` mutably (auto-initializing if needed).
    pub fn events_mut<E: Send + Sync + 'static>(&mut self) -> &mut Events<E> {
        self.get_or_insert_default::<Events<E>>()
    }
}
