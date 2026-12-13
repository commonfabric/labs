#![cfg(not(target_arch = "wasm32"))]

use commonfabric_core_exec::{
    Value,
    effects::embed::{EmbeddingBinding, decode_embedding_response, index_key},
    outbox::{
        Failure,
        derived::{embedding_parameters, request_digest},
    },
};
use commonfabric_core_ir::{bundle::content_hash, plan::VectorOrigin};
use commonfabric_core_oplib::{
    Fuel,
    vector::{Metric, Prepared},
};

const MODEL: EmbeddingBinding = EmbeddingBinding {
    sink_id: [1; 32],
    model_id: [2; 32],
    dimension: 2,
};

#[test]
fn model_and_dimension_identify_both_the_request_and_its_vector() {
    let params = embedding_parameters(MODEL.model_id, MODEL.dimension);
    assert_eq!(MODEL.parameters(), params);
    assert_eq!(
        MODEL.digest(b"query"),
        request_digest(MODEL.sink_id, &params, b"query")
    );
    assert_eq!(
        MODEL.origin(),
        VectorOrigin::Model {
            digest: content_hash(&params)
        }
    );
    for binding in [
        EmbeddingBinding {
            dimension: 3,
            ..MODEL
        },
        EmbeddingBinding {
            model_id: [3; 32],
            ..MODEL
        },
    ] {
        assert_ne!(binding.digest(b"query"), MODEL.digest(b"query"));
        assert_ne!(binding.origin(), MODEL.origin());
    }
}

#[test]
fn decoded_components_keep_their_binary32_bits_and_bound_origin() {
    let values = [-0.0_f32, f32::from_bits(1)];
    let bytes = values.map(f32::to_be_bytes).concat();
    let Value::Vector { origin, components } = decode_embedding_response(MODEL, &bytes).unwrap()
    else {
        panic!("Expected a vector");
    };
    assert_eq!(origin, MODEL.origin());
    assert_eq!(
        components.iter().map(|c| c.bits()).collect::<Vec<_>>(),
        values.map(f32::to_bits)
    );
}

#[test]
fn invalid_lengths_metadata_and_nonfinite_components_fail_decoding() {
    for n in [0, 1, 4, 7, 9, 12, 40] {
        assert_eq!(
            decode_embedding_response(MODEL, &vec![0; n]),
            Err(Failure::Decode)
        );
    }
    for dimension in [0, usize::MAX, usize::MAX / 4 + 1] {
        assert_eq!(
            decode_embedding_response(EmbeddingBinding { dimension, ..MODEL }, &[]),
            Err(Failure::Decode)
        );
    }
    for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let bytes = [1.0, value].map(f32::to_be_bytes).concat();
        assert_eq!(
            decode_embedding_response(MODEL, &bytes),
            Err(Failure::Decode)
        );
    }
}

#[test]
fn a_different_origin_skips_component_access_for_both_metrics() {
    let bytes = [1.0, 0.0].map(f32::to_be_bytes).concat();
    let key = |binding| {
        index_key(&decode_embedding_response(binding, &bytes).unwrap())
            .unwrap()
            .unwrap()
    };
    let old = key(MODEL);
    let new = key(EmbeddingBinding {
        model_id: [3; 32],
        ..MODEL
    });
    for metric in [Metric::Cosine, Metric::Euclidean] {
        let mut fuel = Fuel::new(1000);
        let target = Prepared::new(&new, metric, &mut fuel).unwrap();
        let components = old
            .components()
            .iter()
            .copied()
            .inspect(|_| panic!("Read a component of another model"));
        assert_eq!(
            target
                .distance(old.source(), components, &mut fuel)
                .unwrap(),
            None
        );
        assert_eq!(
            target
                .distance(new.source(), new.components().iter().copied(), &mut fuel)
                .unwrap(),
            Some(0.0)
        );
    }
    assert_eq!(index_key(&Value::Undefined).unwrap(), None);
}
