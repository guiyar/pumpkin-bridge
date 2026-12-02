use azalea::BlockPos;
use std::collections::HashMap;

#[derive(Clone, Copy)]
pub struct ParticleSpawnerId(pub u32);

#[derive(Clone)]
pub struct ActiveSpawner {
    pub definition: usize,
    pub emissions: Vec<ParticleSpawnerId>,
}

// tracks which particle spawners are currently registered client-side
#[derive(Clone, Default)]
pub struct ParticleSpawnerState {
    /// pos -> (index into s2c::particles::SPAWNER_DEFS, server_ids of emissions)
    active: HashMap<BlockPos, ActiveSpawner>,
    next_id: u32,
}

impl ParticleSpawnerState {
    pub fn active_count(&self) -> usize {
        self.active.len()
    }

    pub fn get(&self, pos: &BlockPos) -> Option<ActiveSpawner> {
        self.active.get(pos).cloned()
    }

    pub fn remove(&mut self, pos: &BlockPos) -> Option<ActiveSpawner> {
        self.active.remove(pos)
    }

    // allocates fresh server_ids and tracks them for pos
    pub fn insert(
        &mut self,
        pos: BlockPos,
        def_index: usize,
        count: usize,
    ) -> Vec<ParticleSpawnerId> {
        let ids: Vec<ParticleSpawnerId> = (0..count)
            .map(|_| {
                let id = self.next_id;
                self.next_id = self.next_id.wrapping_add(1);
                ParticleSpawnerId(id)
            })
            .collect();
        self.active.insert(
            pos,
            ActiveSpawner {
                definition: def_index,
                emissions: ids.clone(),
            },
        );
        ids
    }

    pub fn take_all(&mut self) -> Vec<ParticleSpawnerId> {
        self.active
            .drain()
            .flat_map(|(_, spawner)| spawner.emissions)
            .collect()
    }
}
