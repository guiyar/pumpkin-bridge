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
    #[cfg(feature = "profiling")]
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

    pub fn take_section(&mut self, section: super::MinecraftSectionPos) -> Vec<ParticleSpawnerId> {
        self.take_matching(|pos| {
            pos.x.div_euclid(16) == i32::from(section.x)
                && pos.y.div_euclid(16) == i32::from(section.y)
                && pos.z.div_euclid(16) == i32::from(section.z)
        })
    }

    pub fn take_column(&mut self, x: i16, z: i16) -> Vec<ParticleSpawnerId> {
        self.take_matching(|pos| {
            pos.x.div_euclid(16) == i32::from(x) && pos.z.div_euclid(16) == i32::from(z)
        })
    }

    fn take_matching(
        &mut self,
        mut matches: impl FnMut(&BlockPos) -> bool,
    ) -> Vec<ParticleSpawnerId> {
        self.active
            .extract_if(|pos, _| matches(pos))
            .flat_map(|(_, spawner)| spawner.emissions)
            .collect()
    }

    pub fn take_all(&mut self) -> Vec<ParticleSpawnerId> {
        self.active
            .drain()
            .flat_map(|(_, spawner)| spawner.emissions)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::MinecraftSectionPos;

    #[test]
    fn unloading_negative_sections_and_columns_returns_only_their_emissions() {
        let mut particles = ParticleSpawnerState::default();
        let lower = BlockPos {
            x: -1,
            y: -1,
            z: 16,
        };
        let upper = BlockPos { y: 0, ..lower };
        let neighbor = BlockPos { x: 0, ..lower };
        particles.insert(lower, 0, 2);
        particles.insert(upper, 0, 1);
        particles.insert(neighbor, 0, 1);

        let removed = particles.take_section(MinecraftSectionPos { x: -1, y: -1, z: 1 });
        assert_eq!(removed.iter().map(|id| id.0).collect::<Vec<_>>(), [0, 1]);
        assert!(particles.get(&upper).is_some());
        assert_eq!(particles.take_column(-1, 1)[0].0, 2);
        assert!(particles.take_column(-1, 1).is_empty());
        assert!(particles.get(&neighbor).is_some());
    }
}
