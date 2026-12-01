use super::Point;

/// `java.util.Random`: общий источник можно передавать между игровыми системами.
pub struct JavaRandom(u64);

impl JavaRandom {
    const MULTIPLIER: u64 = 0x5DEECE66D;
    const MASK: u64 = (1 << 48) - 1;

    pub fn new(seed: i64) -> Self {
        Self((seed as u64 ^ Self::MULTIPLIER) & Self::MASK)
    }

    fn next(&mut self, bits: u32) -> u32 {
        self.0 = self.0.wrapping_mul(Self::MULTIPLIER).wrapping_add(11) & Self::MASK;
        (self.0 >> (48 - bits)) as u32
    }

    /// `Random.nextBoolean`.
    pub fn next_boolean(&mut self) -> bool {
        self.next(1) != 0
    }

    pub fn next_float(&mut self) -> f32 {
        self.next(24) as f32 / (1u32 << 24) as f32
    }

    /// `Random.nextDouble`: 53 случайных бита (26 + 27).
    pub fn next_double(&mut self) -> f64 {
        let high = u64::from(self.next(26)) << 27;
        let low = u64::from(self.next(27));
        (high + low) as f64 * (1.0 / (1u64 << 53) as f64)
    }

    /// `Random.nextInt(bound)` без смещения от простого остатка по модулю.
    pub fn next_int(&mut self, bound: u32) -> u32 {
        assert!((1..=i32::MAX as u32).contains(&bound));
        loop {
            let bits = self.next(31);
            if bound.is_power_of_two() {
                return ((u64::from(bound) * u64::from(bits)) >> 31) as u32;
            }
            let value = bits % bound;
            if bits - value + (bound - 1) <= i32::MAX as u32 {
                return value;
            }
        }
    }
}

const MAX_CAPACITY: usize = 1 << 30;

/// Порядок `HashSet<Point>` JDK 25 для обычных корзин. Деревья при
/// патологическом количестве коллизий (радиусы больше игровых) не моделируются.
pub(super) struct Candidates {
    points: Vec<Point>,
    capacity: usize,
}

impl Candidates {
    pub(super) fn new(radius: u16) -> Self {
        let expected = u64::from(radius).pow(2).saturating_sub(1);
        let capacity = ((expected * 4).div_ceil(3)).clamp(1, MAX_CAPACITY as u64) as usize;
        Self {
            points: Vec::new(),
            capacity: capacity.next_power_of_two(),
        }
    }

    fn bucket(point: Point, capacity: usize) -> usize {
        let hash = 31 * u32::from(point.0) + u32::from(point.1);
        ((hash ^ (hash >> 16)) as usize) & (capacity - 1)
    }

    pub(super) fn push(&mut self, point: Point) {
        // На маленьких таблицах девятый элемент в корзине вызывает resize
        // ещё до достижения порога загрузки, а не превращение в дерево.
        if self.capacity < 64 {
            let bucket = Self::bucket(point, self.capacity);
            if self
                .points
                .iter()
                .filter(|&&p| Self::bucket(p, self.capacity) == bucket)
                .count()
                >= 8
            {
                self.capacity *= 2;
            }
        }
        self.points.push(point);
        if self.capacity < MAX_CAPACITY && self.points.len() > self.capacity * 3 / 4 {
            self.capacity *= 2;
        }
    }

    pub(super) fn choose_except(mut self, start: Point, rng: &mut JavaRandom) -> Option<Point> {
        // Java удаляет старт после роста таблицы. Удаление не уменьшает её.
        self.points.retain(|&p| p != start);
        match self.points.len() {
            0 => None,
            1 => Some(self.points[0]),
            count => {
                self.points.sort_by_key(|&p| Self::bucket(p, self.capacity));
                Some(self.points[rng.next_int(count as u32) as usize])
            }
        }
    }
}
