/// We anchor on the latest `total_ticks` we saw, then advance it by the change in
/// `game_time` to get a continuously-updating daytime phase.
#[derive(Clone, Copy, Default)]
pub struct TimeState {
    /// the most recent world-clock total_ticks (daylight-cycle tick counter).
    pub clock_total: WorldClockTicks,
    /// the game_time value that was present when `clock_total` was last updated.
    pub anchor_game_time: GameTicks,
}

#[derive(Clone, PartialEq, Copy)]
pub enum Dimensions {
    Overworld,
    Nether,
    End,
    Custom, // assumes overworld height
}

// tracks whether we're between a ChunkBatchStart and its ChunkBatchFinished
#[derive(Clone, Copy, Default)]
pub struct ChunkBatchState {
    pub active: bool,
}

// default for sections we never got light data for
const UNKNOWN_LIGHT: u8 = 14;

#[derive(Clone, Copy)]
pub struct SectionLighting {
    pub sky: [u8; 4096],
    pub block: [u8; 4096],
}

#[derive(Clone, Copy)]
pub struct LightLevels {
    pub sky: u8,
    pub block: u8,
}

#[derive(Clone, Copy, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct MinecraftSectionPos {
    pub x: i16,
    pub y: i16,
    pub z: i16,
}

const MAX_LIGHT_SECTIONS: usize = 8192;

#[derive(Clone)]
pub(super) enum PackedLight {
    Uniform(u8),
    Voxels(Box<[u8; 4096]>),
}

impl PackedLight {
    pub(super) fn at(&self, index: usize) -> LightLevels {
        let byte = match self {
            Self::Uniform(byte) => *byte,
            Self::Voxels(bytes) => bytes[index],
        };
        LightLevels {
            sky: byte & 15,
            block: byte >> 4,
        }
    }
}

// Upper bounds in nanoseconds. The final bin holds all larger samples.
#[cfg(feature = "profiling")]
const TIMING_BOUNDS: [u128; 11] = [
    10_000,
    25_000,
    50_000,
    100_000,
    250_000,
    500_000,
    1_000_000,
    2_000_000,
    5_000_000,
    20_000_000,
    100_000_000,
];

#[cfg(feature = "profiling")]
#[derive(Clone, Default)]
pub(crate) struct TimingHistogram {
    pub(crate) bins: [u64; TIMING_BOUNDS.len() + 1],
}

#[cfg(feature = "profiling")]
impl TimingHistogram {
    pub(crate) fn record(&mut self, elapsed: std::time::Duration) {
        let index = TIMING_BOUNDS.partition_point(|&bound| elapsed.as_nanos() > bound);
        self.bins[index] += 1;
    }
}

#[cfg(feature = "profiling")]
#[derive(Clone, Default)]
pub(crate) struct TerrainTrace {
    #[cfg(feature = "profiling")]
    pub(crate) chunk_decode: TimingHistogram,
    #[cfg(feature = "profiling")]
    pub(crate) section_convert: TimingHistogram,
}

#[derive(Clone, Default)]
pub struct LightCache {
    pub delivery: TerrainDelivery,
    #[cfg(feature = "profiling")]
    pub(crate) trace: Option<TerrainTrace>,
    #[cfg(feature = "profiling")]
    pub(crate) trace_teleport: bool,
    sections: std::collections::HashMap<MinecraftSectionPos, (u64, PackedLight)>,
    oldest: std::collections::BTreeSet<(u64, MinecraftSectionPos)>,
    sequence: u64,
}

impl LightCache {
    pub(crate) fn trace_active(&self) -> bool {
        #[cfg(feature = "profiling")]
        let active = self.trace.is_some();
        #[cfg(not(feature = "profiling"))]
        let active = false;
        active
    }

    pub fn store(&mut self, section: MinecraftSectionPos, sky: &[u8; 4096], block: &[u8; 4096]) {
        self.remove_section(section);
        if self.sections.len() >= MAX_LIGHT_SECTIONS
            && let Some((_, oldest)) = self.oldest.first().copied()
        {
            self.remove_section(oldest);
        }
        let pack = |index: usize| (sky[index] & 15) | ((block[index] & 15) << 4);
        let first = pack(0);
        let light = if (1..4096).all(|index| pack(index) == first) {
            PackedLight::Uniform(first)
        } else {
            PackedLight::Voxels(Box::new(std::array::from_fn(pack)))
        };
        self.sequence += 1;
        self.oldest.insert((self.sequence, section));
        self.sections.insert(section, (self.sequence, light));
    }

    pub fn remove_section(&mut self, section: MinecraftSectionPos) {
        if let Some((stamp, _)) = self.sections.remove(&section) {
            self.oldest.remove(&(stamp, section));
        }
    }

    pub fn forget_column(&mut self, x: i16, z: i16) {
        self.sections.retain(|pos, (stamp, _)| {
            if pos.x == x && pos.z == z {
                self.oldest.remove(&(*stamp, *pos));
                false
            } else {
                true
            }
        });
    }

    pub(super) fn packed_section(&mut self, section: MinecraftSectionPos) -> Option<&PackedLight> {
        let (stamp, light) = self.sections.get_mut(&section)?;
        self.oldest.remove(&(*stamp, section));
        self.sequence += 1;
        *stamp = self.sequence;
        self.oldest.insert((*stamp, section));
        Some(light)
    }

    pub fn section_levels(
        &mut self,
        section: MinecraftSectionPos,
    ) -> impl Fn(usize) -> LightLevels + '_ {
        let cached = self.packed_section(section);
        move |index| {
            cached.map_or(
                LightLevels {
                    sky: UNKNOWN_LIGHT,
                    block: UNKNOWN_LIGHT,
                },
                |light| light.at(index),
            )
        }
    }

    pub fn get_section(&mut self, section: MinecraftSectionPos) -> SectionLighting {
        let Some(light) = self.packed_section(section) else {
            return SectionLighting {
                sky: [UNKNOWN_LIGHT; 4096],
                block: [UNKNOWN_LIGHT; 4096],
            };
        };
        SectionLighting {
            sky: std::array::from_fn(|i| light.at(i).sky),
            block: std::array::from_fn(|i| light.at(i).block),
        }
    }

    pub fn get_node(&self, x: i32, y: i32, z: i32) -> LightLevels {
        let fallback = LightLevels {
            sky: UNKNOWN_LIGHT,
            block: UNKNOWN_LIGHT,
        };
        let (Ok(x_section), Ok(y_section), Ok(z_section)) = (
            i16::try_from(x.div_euclid(16)),
            i16::try_from(y.div_euclid(16)),
            i16::try_from(z.div_euclid(16)),
        ) else {
            return fallback;
        };
        let section = MinecraftSectionPos {
            x: x_section,
            y: y_section,
            z: z_section,
        };
        let idx = x.rem_euclid(16) as usize
            + (y.rem_euclid(16) as usize) * 16
            + (z.rem_euclid(16) as usize) * 256;
        self.sections
            .get(&section)
            .map_or(fallback, |(_, light)| light.at(idx))
    }

    #[cfg(feature = "profiling")]
    pub fn usage(&self) -> (usize, usize) {
        let payload = self
            .sections
            .values()
            .map(|(_, light)| match light {
                PackedLight::Uniform(_) => 1,
                PackedLight::Voxels(_) => 4096,
            })
            .sum();
        (self.sections.len(), payload)
    }

    pub fn clear(&mut self) {
        self.sections.clear();
        self.oldest.clear();
        self.sequence = 0;
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct LuantiMapBlockPos(glam::I16Vec3);

impl LuantiMapBlockPos {
    pub fn from_packet(pos: glam::I16Vec3) -> Self {
        Self(pos)
    }

    pub fn minecraft_section(self) -> MinecraftSectionPos {
        MinecraftSectionPos {
            x: !self.0.x,
            y: self.0.y,
            z: self.0.z,
        }
    }

    pub fn into_packet(self) -> glam::I16Vec3 {
        self.0
    }
}

pub const STREAMING_MAPBLOCK_WINDOW: usize = 256;

#[derive(Clone, Default)]
pub struct TerrainDelivery {
    available: std::collections::HashSet<LuantiMapBlockPos>,
    resident: std::collections::HashSet<LuantiMapBlockPos>,
    pending:
        std::collections::HashMap<LuantiMapBlockPos, std::collections::VecDeque<MapBlockCredit>>,
    outstanding: usize,
}

#[derive(Clone, Copy)]
struct MapBlockCredit {
    terrain: bool,
    #[cfg(feature = "profiling")]
    sent_at: Option<std::time::Instant>,
}

impl TerrainDelivery {
    pub fn is_resident(&self, block: LuantiMapBlockPos) -> bool {
        self.resident.contains(&block)
    }

    #[cfg(feature = "profiling")]
    pub fn resident_count(&self) -> usize {
        self.resident.len()
    }

    #[cfg(feature = "profiling")]
    pub fn ready_count(&self) -> usize {
        self.available.len()
    }

    pub fn outstanding(&self) -> usize {
        self.outstanding
    }

    pub fn sent(&mut self, block: LuantiMapBlockPos, terrain: bool, _trace: bool) {
        if terrain {
            self.resident.insert(block);
        }
        self.pending
            .entry(block)
            .or_default()
            .push_back(MapBlockCredit {
                terrain,
                #[cfg(feature = "profiling")]
                sent_at: _trace.then(std::time::Instant::now),
            });
        self.outstanding += 1;
    }

    pub fn acknowledge(&mut self, block: LuantiMapBlockPos) -> Option<std::time::Duration> {
        #[cfg(feature = "profiling")]
        let mut elapsed = None;
        if let Some(queue) = self.pending.get_mut(&block) {
            if let Some(credit) = queue.pop_front() {
                self.outstanding -= 1;
                #[cfg(feature = "profiling")]
                {
                    elapsed = credit.sent_at.map(|sent| sent.elapsed());
                }
                if credit.terrain {
                    self.available.insert(block);
                }
            }
            if queue.is_empty() {
                self.pending.remove(&block);
            }
        }
        #[cfg(not(feature = "profiling"))]
        let elapsed = None;
        elapsed
    }

    pub fn invalidate(&mut self, block: LuantiMapBlockPos) {
        self.resident.remove(&block);
        self.available.remove(&block);
        if let Some(queue) = self.pending.get_mut(&block) {
            queue.iter_mut().for_each(|credit| credit.terrain = false);
        }
    }

    pub fn take_resident(&mut self) -> Vec<LuantiMapBlockPos> {
        self.resident.drain().collect()
    }

    pub fn reset(&mut self) {
        self.available.clear();
        for queue in self.pending.values_mut() {
            queue.iter_mut().for_each(|credit| credit.terrain = false);
        }
    }

    pub fn needs_send(&self, block: LuantiMapBlockPos) -> bool {
        !self.available.contains(&block)
            && !self
                .pending
                .get(&block)
                .is_some_and(|queue| queue.iter().any(|credit| credit.terrain))
    }

    pub fn forget_column(&mut self, x: i16, z: i16) {
        self.available
            .retain(|block| block.0.x != x || block.0.z != z);
        for (block, queue) in &mut self.pending {
            if block.0.x == x && block.0.z == z {
                queue.iter_mut().for_each(|credit| credit.terrain = false);
            }
        }
    }

    pub fn ready(&self, required: &[LuantiMapBlockPos]) -> bool {
        required.iter().all(|block| self.available.contains(block))
    }
}

pub fn checked_mapblock(x: i32, y: i32, z: i32) -> Option<LuantiMapBlockPos> {
    const LIMIT: i32 = 31007 / 16;
    let x = x.checked_neg()?.checked_sub(1)?;
    [x, y, z]
        .iter()
        .all(|v| (-LIMIT - 1..=LIMIT).contains(v))
        .then(|| LuantiMapBlockPos(glam::i16vec3(x as i16, y as i16, z as i16)))
}

pub fn required_blocks(pos: super::player::LuantiWirePosition) -> Option<Vec<LuantiMapBlockPos>> {
    let p = pos.nodes().components();
    let low = (p + glam::vec3(-0.31, -0.1, -0.31) + 0.5).floor();
    let high = (p + glam::vec3(0.31, 1.7, 0.31) + 0.5).floor();
    if !low.is_finite()
        || !high.is_finite()
        || low.min_element() < -31007.0
        || high.max_element() > 31007.0
    {
        return None;
    }
    let low = low.as_ivec3() >> 4_i32;
    let high = high.as_ivec3() >> 4_i32;
    let mut required = Vec::new();
    for x in low.x..=high.x {
        for y in low.y..=high.y {
            for z in low.z..=high.z {
                required.push(LuantiMapBlockPos(glam::i16vec3(
                    x as i16, y as i16, z as i16,
                )));
            }
        }
    }
    Some(required)
}

#[cfg(test)]
mod terrain_tests {
    use super::*;

    #[test]
    fn stale_acknowledgement_after_world_reset_does_not_release_terrain() {
        let mut delivery = TerrainDelivery::default();
        let block = LuantiMapBlockPos(glam::i16vec3(-1, 0, 0));
        delivery.sent(block, true, true);
        delivery.reset();
        delivery.sent(block, false, false);
        delivery.sent(block, true, false);
        assert_eq!(delivery.outstanding(), 3);
        assert_eq!(
            delivery.acknowledge(block).is_some(),
            cfg!(feature = "profiling")
        );
        assert_eq!(delivery.outstanding(), 2);
        assert!(!delivery.ready(&[block]));
        assert!(delivery.acknowledge(block).is_none());
        assert_eq!(delivery.outstanding(), 1);
        assert!(!delivery.ready(&[block]));
        delivery.acknowledge(block);
        assert!(delivery.ready(&[block]));
        assert_eq!(delivery.outstanding(), 0);
        delivery.invalidate(block);
        delivery.acknowledge(block);
        assert!(!delivery.ready(&[block]));
        assert_eq!(delivery.outstanding(), 0);
    }

    #[test]
    fn footprint_crosses_chunk_and_section_edges() {
        let required = required_blocks(super::super::player::LuantiWirePosition::from_packet(
            glam::vec3(155.0, 155.0, 155.0),
        ))
        .unwrap();
        assert_eq!(required.len(), 8);
        assert!(
            required_blocks(super::super::player::LuantiWirePosition::from_packet(
                glam::Vec3::splat(f32::NAN)
            ))
            .is_none()
        );
        assert!(checked_mapblock(i32::MIN, 0, 0).is_none());
    }
}

#[derive(Clone, Copy, Default)]
pub struct WorldClockTicks(pub u64);

#[derive(Clone, Copy, Default)]
pub struct GameTicks(pub u64);

#[cfg(test)]
mod light_cache_tests {
    use super::*;

    #[test]
    fn lru_bound_and_column_eviction_preserve_residency() {
        let mut cache = LightCache::default();
        for y in 0..MAX_LIGHT_SECTIONS {
            cache.store(
                MinecraftSectionPos {
                    x: -1,
                    y: y as i16,
                    z: 0,
                },
                &[3; 4096],
                &[9; 4096],
            );
        }
        let first = MinecraftSectionPos { x: -1, y: 0, z: 0 };
        assert_eq!(cache.get_section(first).sky[0], 3);
        let other = MinecraftSectionPos { x: 1, y: 0, z: 0 };
        cache.store(other, &[4; 4096], &[7; 4096]);
        assert_eq!(cache.sections.len(), MAX_LIGHT_SECTIONS);
        assert!(cache.sections.contains_key(&first));
        assert!(
            !cache
                .sections
                .contains_key(&MinecraftSectionPos { y: 1, ..first })
        );
        let wire = checked_mapblock(-1, 0, 0).unwrap();
        cache.delivery.sent(wire, true, false);
        cache.forget_column(-1, 0);
        assert_eq!(cache.sections.len(), 1);
        assert_eq!(cache.delivery.take_resident(), [wire]);
    }

    #[test]
    fn packed_light_keeps_channels_and_negative_positions() {
        let mut cache = LightCache::default();
        let pos = MinecraftSectionPos { x: -1, y: 0, z: 0 };
        let mut sky = [0; 4096];
        sky[15] = 12;
        cache.store(pos, &sky, &[7; 4096]);
        let levels = cache.get_node(-1, 0, 0);
        assert_eq!((levels.sky, levels.block), (12, 7));
        cache.remove_section(pos);
        assert_eq!(cache.get_node(-1, 0, 0).sky, UNKNOWN_LIGHT);
    }
}
