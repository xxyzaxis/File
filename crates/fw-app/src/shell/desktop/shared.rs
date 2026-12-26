use std::cell::{Ref, RefCell, RefMut};
use std::rc::Rc;

use gpui::*;
use fw_core::desktop::store::Store;

use super::view::DesktopView;

#[derive(Clone)]
pub struct SharedStore(Rc<RefCell<Store>>);

impl SharedStore {
	pub fn new(store: Store) -> SharedStore {
		SharedStore(Rc::new(RefCell::new(store)))
	}
	pub fn get(&self) -> Ref<'_, Store> {
		self.0.borrow()
	}
	pub fn edit(&self) -> RefMut<'_, Store> {
		self.0.borrow_mut()
	}
	pub fn replace(&self, store: Store) {
		*self.0.borrow_mut() = store;
	}
}

#[derive(Clone, Default)]
pub struct Peers(Rc<RefCell<Vec<WeakEntity<DesktopView>>>>);

impl Peers {
	pub fn add(&self, V: WeakEntity<DesktopView>) {

		self.prune();
		self.0.borrow_mut().push(V);

	}

	pub fn prune(&self) {
		self.0.borrow_mut().retain(|W| W.upgrade().is_some());
	}

	pub fn all(&self) -> Vec<WeakEntity<DesktopView>> {
		self.0.borrow().clone()
	}

	pub fn for_others(&self, Me: EntityId, Cx: &mut App, F: impl Fn(&mut DesktopView, &mut Context<DesktopView>)) {
		for W in self.all() {
			if W.entity_id() == Me {
				continue;
			}
			let _ = W.update(Cx, |V, Cx| F(V, Cx));
		}
	}
}

#[cfg(test)]
mod tests {
	use super::SharedStore;
	use fw_core::desktop::store::Store;

	#[test]
	fn views_that_hold_the_handle_see_each_others_changes() {

		let A = SharedStore::new(Store::default());
		let B = A.clone();
		A.edit().set_align_to_grid(false);
		assert!(!B.get().align_to_grid, "one store, two handles");
		B.edit().set_sort(fw_core::desktop::store::SortPref { key: fw_core::desktop::store::SortName::Size, descending: true });
		assert!(A.get().sort.descending);
		A.replace(Store::default());
		assert!(B.get().align_to_grid, "a fresh store replaces the one both hold");

	}
}
