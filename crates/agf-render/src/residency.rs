//! Mesh identities belong to a renderer. wgpu retains the underlying allocations
//! for submitted command buffers after a mesh leaves this table.
use anyhow::{Context, Result, ensure};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MeshHandle {
    slot: u32,
    generation: u32,
    device_epoch: u64,
}

pub(super) struct MeshSlots<T> {
    epoch: u64,
    slots: Vec<(u32, Option<T>)>,
    free: Vec<u32>,
}

impl<T> MeshSlots<T> {
    pub fn new(epoch: u64) -> Self {
        Self {
            epoch,
            slots: Vec::new(),
            free: Vec::new(),
        }
    }

    pub fn insert(&mut self, value: T) -> Result<MeshHandle> {
        let slot = if let Some(slot) = self.free.pop() {
            self.slots[slot as usize].1 = Some(value);
            slot
        } else {
            let slot = u32::try_from(self.slots.len()).context("mesh slot limit exceeded")?;
            self.slots.push((1, Some(value)));
            slot
        };
        Ok(MeshHandle {
            slot,
            generation: self.slots[slot as usize].0,
            device_epoch: self.epoch,
        })
    }

    pub fn get(&self, handle: MeshHandle) -> Result<&T> {
        ensure!(
            handle.device_epoch == self.epoch,
            "mesh belongs to another device epoch"
        );
        self.slots
            .get(handle.slot as usize)
            .filter(|(generation, _)| *generation == handle.generation)
            .and_then(|(_, value)| value.as_ref())
            .context("stale mesh handle")
    }

    pub fn get_mut(&mut self, handle: MeshHandle) -> Result<&mut T> {
        ensure!(
            handle.device_epoch == self.epoch,
            "mesh belongs to another device epoch"
        );
        self.slots
            .get_mut(handle.slot as usize)
            .filter(|(generation, _)| *generation == handle.generation)
            .and_then(|(_, value)| value.as_mut())
            .context("stale mesh handle")
    }

    pub fn retire(&mut self, handle: MeshHandle) {
        // Called once, from the owning cache's removal callback.
        let (generation, value) = &mut self.slots[handle.slot as usize];
        debug_assert_eq!(
            (*generation, self.epoch),
            (handle.generation, handle.device_epoch)
        );
        *value = None;
        if let Some(next) = generation.checked_add(1) {
            *generation = next;
            self.free.push(handle.slot);
        }
    }
}
