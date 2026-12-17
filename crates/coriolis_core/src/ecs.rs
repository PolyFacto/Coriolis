//! A deliberately small entity-component store.
//!
//! An [`Entity`] is an identifier; what it is made of are [`Component`]s,
//! plain values kept in one storage per type. Systems are functions run by a
//! [`Schedule`] in the order they were added, which never changes while a
//! program runs: the same inputs always give the same outcome.
//!
//! Entities are visited by increasing index, and a new entity takes the
//! lowest free index, so the order in which entities are processed is fixed
//! too.

use std::any::{Any, TypeId};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

/// Identifier of something that exists in a [`World`].
///
/// An identifier stops being valid when its entity is removed, even if the
/// same index is given to a new entity later.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Entity {
    index: usize,
    generation: u32,
}

impl Entity {
    /// Position of the entity in every storage. Indices are reused.
    #[must_use]
    pub fn index(self) -> usize {
        self.index
    }
}

/// A value that can be attached to an entity.
///
/// The type names the storage that holds its values, so that a component
/// can change storage without any change to the code that uses it.
pub trait Component: Send + Sized + 'static {
    /// Where the values of this component are kept.
    type Storage: ComponentStorage<Self>;
}

/// Where the values of one component are kept, by entity index.
pub trait ComponentStorage<T: 'static>: Default + Send + 'static {
    /// Sets the value at `index`; returns the one it replaces.
    fn insert(&mut self, index: usize, value: T) -> Option<T>;

    /// Takes the value at `index` out.
    fn remove(&mut self, index: usize) -> Option<T>;

    /// The value at `index`.
    fn get(&self, index: usize) -> Option<&T>;

    /// The value at `index`, to change it.
    fn get_mut(&mut self, index: usize) -> Option<&mut T>;

    /// Every value with its index, by increasing index.
    fn iter(&self) -> impl Iterator<Item = (usize, &T)>;
}

/// A storage with one slot per entity index, for components most entities
/// have.
#[derive(Debug, Clone, PartialEq)]
pub struct DenseStorage<T> {
    slots: Vec<Option<T>>,
}

impl<T> Default for DenseStorage<T> {
    fn default() -> Self {
        Self { slots: Vec::new() }
    }
}

impl<T: Send + 'static> ComponentStorage<T> for DenseStorage<T> {
    fn insert(&mut self, index: usize, value: T) -> Option<T> {
        if self.slots.len() <= index {
            self.slots.resize_with(index + 1, || None);
        }
        self.slots.get_mut(index)?.replace(value)
    }

    fn remove(&mut self, index: usize) -> Option<T> {
        self.slots.get_mut(index)?.take()
    }

    fn get(&self, index: usize) -> Option<&T> {
        self.slots.get(index)?.as_ref()
    }

    fn get_mut(&mut self, index: usize) -> Option<&mut T> {
        self.slots.get_mut(index)?.as_mut()
    }

    fn iter(&self) -> impl Iterator<Item = (usize, &T)> {
        self.slots
            .iter()
            .enumerate()
            .filter_map(|(index, slot)| Some((index, slot.as_ref()?)))
    }
}

/// A storage of any component, as the world sees it when it does not know
/// the component's type.
trait Column: Send {
    fn remove_at(&mut self, index: usize);
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

/// The storage of one component type.
struct TypedColumn<T: Component>(T::Storage);

impl<T: Component> Column for TypedColumn<T> {
    fn remove_at(&mut self, index: usize) {
        self.0.remove(index);
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// Every entity and its components.
#[derive(Default)]
pub struct World {
    /// Generation of the entity that holds or last held each index.
    generations: Vec<u32>,
    /// Whether each index currently belongs to an entity.
    alive: Vec<bool>,
    /// Indices that belong to no entity, lowest first.
    free: BinaryHeap<Reverse<usize>>,
    columns: HashMap<TypeId, Box<dyn Column>>,
}

impl World {
    /// An empty world.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates an entity with no component, at the lowest free index.
    pub fn spawn(&mut self) -> Entity {
        if let Some(Reverse(index)) = self.free.pop()
            && let (Some(generation), Some(alive)) =
                (self.generations.get(index), self.alive.get_mut(index))
        {
            *alive = true;
            return Entity {
                index,
                generation: *generation,
            };
        }
        self.generations.push(0);
        self.alive.push(true);
        Entity {
            index: self.generations.len() - 1,
            generation: 0,
        }
    }

    /// Removes an entity and all its components. Returns whether it existed.
    pub fn despawn(&mut self, entity: Entity) -> bool {
        if !self.is_alive(entity) {
            return false;
        }
        for column in self.columns.values_mut() {
            column.remove_at(entity.index);
        }
        if let (Some(generation), Some(alive)) = (
            self.generations.get_mut(entity.index),
            self.alive.get_mut(entity.index),
        ) {
            *generation = generation.wrapping_add(1);
            *alive = false;
            self.free.push(Reverse(entity.index));
        }
        true
    }

    /// Whether the identifier still names an entity.
    #[must_use]
    pub fn is_alive(&self, entity: Entity) -> bool {
        self.alive.get(entity.index) == Some(&true)
            && self.generations.get(entity.index) == Some(&entity.generation)
    }

    /// Number of entities.
    #[must_use]
    pub fn entity_count(&self) -> usize {
        self.alive.len() - self.free.len()
    }

    /// Attaches a component to an entity; returns the value it replaces.
    /// Nothing is attached to an entity that no longer exists.
    pub fn insert<T: Component>(&mut self, entity: Entity, value: T) -> Option<T> {
        if !self.is_alive(entity) {
            return None;
        }
        self.columns
            .entry(TypeId::of::<T>())
            .or_insert_with(|| Box::new(TypedColumn::<T>(T::Storage::default())))
            .as_any_mut()
            .downcast_mut::<TypedColumn<T>>()?
            .0
            .insert(entity.index, value)
    }

    /// Detaches a component from an entity and returns it.
    pub fn remove<T: Component>(&mut self, entity: Entity) -> Option<T> {
        if !self.is_alive(entity) {
            return None;
        }
        self.storage_mut::<T>()?.remove(entity.index)
    }

    /// A component of an entity.
    #[must_use]
    pub fn get<T: Component>(&self, entity: Entity) -> Option<&T> {
        if !self.is_alive(entity) {
            return None;
        }
        self.storage::<T>()?.get(entity.index)
    }

    /// A component of an entity, to change it.
    pub fn get_mut<T: Component>(&mut self, entity: Entity) -> Option<&mut T> {
        if !self.is_alive(entity) {
            return None;
        }
        self.storage_mut::<T>()?.get_mut(entity.index)
    }

    /// Every entity that has the component, with its value, by increasing
    /// index.
    pub fn iter<T: Component>(&self) -> impl Iterator<Item = (Entity, &T)> {
        self.storage::<T>()
            .into_iter()
            .flat_map(ComponentStorage::iter)
            .filter_map(|(index, value)| {
                let generation = *self.generations.get(index)?;
                Some((Entity { index, generation }, value))
            })
    }

    /// Every entity that has the component, by increasing index. Unlike
    /// [`World::iter`] the list does not borrow the world, so components
    /// can be changed while going through it.
    #[must_use]
    pub fn entities_with<T: Component>(&self) -> Vec<Entity> {
        self.iter::<T>().map(|(entity, _)| entity).collect()
    }

    fn storage<T: Component>(&self) -> Option<&T::Storage> {
        let column = self.columns.get(&TypeId::of::<T>())?;
        Some(&column.as_any().downcast_ref::<TypedColumn<T>>()?.0)
    }

    fn storage_mut<T: Component>(&mut self) -> Option<&mut T::Storage> {
        let column = self.columns.get_mut(&TypeId::of::<T>())?;
        Some(&mut column.as_any_mut().downcast_mut::<TypedColumn<T>>()?.0)
    }
}

/// A function that reads and changes the world during one step. `C` is
/// what the step needs besides the world, such as tuning values.
pub type System<C> = fn(&mut World, &mut C);

/// Systems run one after the other, always in the order they were added.
pub struct Schedule<C> {
    systems: Vec<(&'static str, System<C>)>,
}

impl<C> Default for Schedule<C> {
    fn default() -> Self {
        Self {
            systems: Vec::new(),
        }
    }
}

impl<C> Schedule<C> {
    /// A schedule with no system.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a system after those already there. `name` identifies it in
    /// diagnostics.
    #[must_use]
    pub fn with(mut self, name: &'static str, system: System<C>) -> Self {
        self.systems.push((name, system));
        self
    }

    /// Names of the systems, in the order they run.
    pub fn names(&self) -> impl Iterator<Item = &'static str> {
        self.systems.iter().map(|(name, _)| *name)
    }

    /// Runs every system once, in order.
    pub fn run(&self, world: &mut World, context: &mut C) {
        for (_, system) in &self.systems {
            system(world, context);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Clone, Copy, PartialEq)]
    struct Position(f32);

    impl Component for Position {
        type Storage = DenseStorage<Self>;
    }

    #[derive(Debug, Clone, Copy, PartialEq)]
    struct Speed(f32);

    impl Component for Speed {
        type Storage = DenseStorage<Self>;
    }

    #[test]
    fn components_are_attached_read_changed_and_detached() {
        let mut world = World::new();
        let entity = world.spawn();
        assert_eq!(world.insert(entity, Position(1.0)), None);
        assert_eq!(world.insert(entity, Position(2.0)), Some(Position(1.0)));
        assert_eq!(world.get::<Position>(entity), Some(&Position(2.0)));
        assert_eq!(world.get::<Speed>(entity), None);
        world.get_mut::<Position>(entity).unwrap().0 = 3.0;
        assert_eq!(world.remove::<Position>(entity), Some(Position(3.0)));
        assert_eq!(world.get::<Position>(entity), None);
    }

    #[test]
    fn removing_an_entity_removes_its_components_and_voids_its_identifier() {
        let mut world = World::new();
        let first = world.spawn();
        world.insert(first, Position(1.0));
        assert!(world.despawn(first));
        assert!(!world.despawn(first));
        assert!(!world.is_alive(first));
        assert_eq!(world.entity_count(), 0);

        let second = world.spawn();
        assert_eq!(second.index(), first.index());
        assert_ne!(second, first);
        assert_eq!(world.get::<Position>(second), None);
        assert_eq!(world.insert(first, Position(5.0)), None);
        assert_eq!(world.get::<Position>(first), None);
        assert_eq!(world.iter::<Position>().count(), 0);
    }

    #[test]
    fn a_new_entity_takes_the_lowest_free_index() {
        let mut world = World::new();
        let entities: Vec<Entity> = (0..4).map(|_| world.spawn()).collect();
        world.despawn(entities[2]);
        world.despawn(entities[0]);
        assert_eq!(world.spawn().index(), 0);
        assert_eq!(world.spawn().index(), 2);
        assert_eq!(world.spawn().index(), 4);
        assert_eq!(world.entity_count(), 5);
    }

    #[test]
    fn entities_are_visited_by_increasing_index() {
        let mut world = World::new();
        let entities: Vec<Entity> = (0..5).map(|_| world.spawn()).collect();
        for entity in [entities[3], entities[0], entities[4]] {
            world.insert(entity, Speed(1.0));
        }
        let visited: Vec<usize> = world
            .iter::<Speed>()
            .map(|(entity, _)| entity.index())
            .collect();
        assert_eq!(visited, [0, 3, 4]);
        assert_eq!(
            world.entities_with::<Speed>(),
            [entities[0], entities[3], entities[4]]
        );
    }

    #[test]
    fn systems_run_in_the_order_they_were_added() {
        fn accelerate(world: &mut World, gain: &mut f32) {
            for entity in world.entities_with::<Speed>() {
                if let Some(speed) = world.get_mut::<Speed>(entity) {
                    speed.0 += *gain;
                }
            }
        }
        fn advance(world: &mut World, _: &mut f32) {
            for entity in world.entities_with::<Position>() {
                let speed = world.get::<Speed>(entity).map_or(0.0, |speed| speed.0);
                if let Some(position) = world.get_mut::<Position>(entity) {
                    position.0 += speed;
                }
            }
        }
        let mut world = World::new();
        let entity = world.spawn();
        world.insert(entity, Position(0.0));
        world.insert(entity, Speed(0.0));

        let schedule = Schedule::new()
            .with("accelerate", accelerate)
            .with("advance", advance);
        assert_eq!(
            schedule.names().collect::<Vec<_>>(),
            ["accelerate", "advance"]
        );
        let mut gain = 2.0;
        schedule.run(&mut world, &mut gain);
        schedule.run(&mut world, &mut gain);
        assert_eq!(world.get::<Position>(entity), Some(&Position(6.0)));
    }
}
