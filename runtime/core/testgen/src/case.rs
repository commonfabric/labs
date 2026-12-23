//! A generated handler with the states it runs in.

use crate::{
    choices::Choices,
    handlers::{Shape, handler},
    schema::Schema,
    state::{Exchange, Pair, pair},
};

/// One generated test case.
pub struct Case {
    pub schema: Schema,
    pub pair: Pair,
    /// The exchange rules of the policy that the labels name.
    pub exchange: Exchange,
    /// The fuel of each run. A small budget stops runs at arbitrary points.
    pub budget: u64,
}

impl Case {
    pub fn new(choices: &mut Choices, shape: Shape<'_>, exchange: Exchange) -> Self {
        let schema = handler(choices, shape);
        let pair = pair(choices, &schema, exchange);
        let budget = if choices.chance(10) {
            choices.below(400) as u64
        } else {
            20_000
        };
        Self {
            schema,
            pair,
            exchange,
            budget,
        }
    }

    /// Generates the case of a seed. Its policy has at most one kind of rule.
    pub fn seeded(seed: u64) -> Self {
        let choices = &mut Choices::seeded(seed);
        let exchange = match choices.below(5) {
            0 => Exchange::Reader,
            1 => Exchange::Release,
            _ => Exchange::None,
        };
        Self::with_exchange(choices, seed, exchange)
    }

    /// Generates the case of a seed whose policy has both kinds of rule.
    pub fn combined(seed: u64) -> Self {
        let choices = &mut Choices::seeded(seed);
        let exchange = if choices.chance(50) {
            Exchange::ReaderThenRelease
        } else {
            Exchange::ReleaseThenReader
        };
        Self::with_exchange(choices, seed, exchange)
    }

    /// Handlers grow with the seed's remainder, so any range of seeds has
    /// short ones and long ones.
    fn with_exchange(choices: &mut Choices, seed: u64, exchange: Exchange) -> Self {
        let length = (seed % 12) as usize + 1;
        let shape = Shape {
            length,
            focus: None,
        };
        Self::new(choices, shape, exchange)
    }
}
