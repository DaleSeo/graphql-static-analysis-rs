//! Reuse of child selection-set summaries within one operation analysis.
//!
//! The traversals reach the same child selection set more than once. ExactCase
//! summarizes a field's children again in every type region that keeps the field, and
//! both modes expand a named fragment again at every spread. The result is the same
//! each time, so a scope that repeats is stored and cloned afterwards.

use super::BooleanLiteral;
use apollo_compiler::collections::HashMap;
use apollo_compiler::executable::{Field, FragmentSpread, InlineFragment, Selection};
use apollo_compiler::{Name, Node};
use std::cell::RefCell;
use std::hash::Hash;

/// Everything a child scope's summary depends on within one analysis. The schema, the
/// document, the request variables and the algebra are fixed while the cache lives.
#[derive(Eq, Hash, PartialEq)]
struct ScopeKey<C> {
    parent_type: Name,
    inherited_boolean_condition: Vec<BooleanLiteral>,
    /// The merged child selections in order, which decides the order of field groups.
    selections: Vec<SelectionKey>,
    context: C,
}

/// A field or an inline fragment is identified by its address in the borrowed
/// document: the same node is the same subtree, and comparing it costs nothing. The
/// pointers are never dereferenced. A spread is compared by fragment name and
/// directives, because every spread of one fragment is a separate node. This lets
/// `{ ...F }` match under every alias.
#[derive(Eq, Hash, PartialEq)]
enum SelectionKey {
    Field(*const Field),
    InlineFragment(*const InlineFragment),
    FragmentSpread(Node<FragmentSpread>),
}

impl From<&Selection> for SelectionKey {
    fn from(selection: &Selection) -> Self {
        match selection {
            Selection::Field(field) => Self::Field(std::ptr::from_ref(&**field)),
            Selection::InlineFragment(fragment) => {
                Self::InlineFragment(std::ptr::from_ref(&**fragment))
            }
            Selection::FragmentSpread(spread) => Self::FragmentSpread(spread.clone()),
        }
    }
}

/// `C` is whatever else a traversal's scope summary depends on.
///
/// A scope reached once holds `None`, so a scope that never repeats costs its key and
/// no clone of its summary. The summary is stored when the scope is reached again.
pub(super) struct ScopeCache<C, V> {
    summaries: RefCell<HashMap<ScopeKey<C>, Option<V>>>,
}

impl<C, V> Default for ScopeCache<C, V> {
    fn default() -> Self {
        Self {
            summaries: RefCell::default(),
        }
    }
}

impl<C: Eq + Hash, V: Clone> ScopeCache<C, V> {
    /// Returns the stored summary of the scope, or computes it.
    pub(super) fn get_or_insert_with<'selection>(
        &self,
        parent_type: &Name,
        inherited_boolean_condition: &[BooleanLiteral],
        selection_sets: impl IntoIterator<Item = &'selection [Selection]>,
        context: C,
        summarize: impl FnOnce() -> V,
    ) -> V {
        let key = ScopeKey {
            parent_type: parent_type.clone(),
            inherited_boolean_condition: inherited_boolean_condition.to_vec(),
            selections: selection_sets
                .into_iter()
                .flatten()
                .map(SelectionKey::from)
                .collect(),
            context,
        };
        let reached_before = match self.summaries.borrow().get(&key) {
            Some(Some(summary)) => return summary.clone(),
            Some(None) => true,
            None => false,
        };
        // No borrow is held across `summarize`, which re-enters the cache for child
        // scopes.
        if !reached_before {
            self.summaries.borrow_mut().insert(key, None);
            return summarize();
        }
        let summary = summarize();
        self.summaries
            .borrow_mut()
            .insert(key, Some(summary.clone()));
        summary
    }
}
