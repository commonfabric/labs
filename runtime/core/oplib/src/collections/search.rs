//! Local search over the values already supplied to a pure operation.

use crate::{
    Fault, Fuel,
    search::{self, Options},
    text::Text,
    tokenize,
    vector::{Metric, Prepared, Vector},
};

use super::{
    Data, Error, Result, UNDEFINED, VALUE_HEADER, bytes_add, elements, number, record, text,
};

const MAX_ROWS: usize = 512;
const MAX_FIELDS: usize = 16;
const MAX_QUERY_UNITS: usize = 512;
const MAX_FIELD_UNITS: usize = 4096;

// Projection records and their scalar slots have fixed overhead. String
// contents and nested arrays are accounted individually before materializing.
const TOKEN_BYTES: usize = 4 * VALUE_HEADER + 2 * ("term".len() + "start".len() + "end".len());
const HIT_BYTES: usize = 3 * VALUE_HEADER + 2 * ("row".len() + "score".len() + "spans".len());
const SPAN_BYTES: usize = 4 * VALUE_HEADER + 2 * ("field".len() + "start".len() + "end".len());
const NEIGHBOR_BYTES: usize = 3 * VALUE_HEADER + 2 * ("row".len() + "distance".len());

fn reserve_projection(
    mut weights: impl Iterator<Item = Result<usize>>,
    fuel: &mut Fuel,
) -> Result<()> {
    let bytes = weights.try_fold(VALUE_HEADER, |total, weight| bytes_add(total, weight?))?;
    fuel.charge(bytes as u64)?;
    Ok(())
}

pub(super) fn run(op: &str, args: Vec<Data>, fuel: &mut Fuel) -> Result<Data> {
    match (op, args.as_slice()) {
        ("tokenize", [source]) => {
            let tokens = tokenize::tokenize(&input_text(source, MAX_FIELD_UNITS)?, fuel)?;
            elements(tokens.len())?;
            reserve_projection(
                tokens
                    .iter()
                    .map(|token| bytes_add(TOKEN_BYTES, 2 * token.term.encode_utf16().count())),
                fuel,
            )?;
            Ok(Data::Array(
                tokens
                    .into_iter()
                    .map(|token| {
                        record([
                            ("term", Data::text(&token.term)),
                            ("start", position(token.start)),
                            ("end", position(token.end)),
                        ])
                    })
                    .collect(),
            ))
        }
        ("toVector", [components]) => {
            let values = numbers(components)?;
            let vector = Vector::new("numbers", &values, fuel)?;
            elements(vector.components().len())?;
            reserve_projection(vector.components().iter().map(|_| Ok(VALUE_HEADER)), fuel)?;
            Ok(Data::Array(
                vector
                    .components()
                    .iter()
                    .map(|value| Data::number(f64::from(*value)))
                    .collect(),
            ))
        }
        ("searchText", [Data::Array(rows), query, Data::Record(options)]) => {
            text_search(rows, query, options, fuel)
        }
        ("nearest", [Data::Array(rows), target, Data::Record(options)]) => {
            nearest(rows, target, options, fuel)
        }
        ("tokenize" | "toVector" | "searchText" | "nearest", _) => Err(Error::InvalidOperands),
        _ => Err(Error::UnknownOperation),
    }
}

fn position(index: usize) -> Data {
    Data::number(index as f64)
}

fn input_text(value: &Data, max: usize) -> Result<Text> {
    let units = text(value)?;
    if units.len() > max {
        return Err(Fault::Range.into());
    }
    Ok(Text::from_utf16(units))
}

fn numbers(value: &Data) -> Result<Vec<f64>> {
    let Data::Array(values) = value else {
        return Err(Error::InvalidOperands);
    };
    values.iter().map(number).collect()
}

fn named<'a>(fields: &'a [(Vec<u16>, Data)], name: &str) -> Result<&'a Data> {
    fields
        .iter()
        .find(|(key, _)| key.iter().copied().eq(name.encode_utf16()))
        .map(|(_, value)| value)
        .ok_or(Error::InvalidOperands)
}

fn text_search(
    rows: &[Data],
    query: &Data,
    options: &[(Vec<u16>, Data)],
    fuel: &mut Fuel,
) -> Result<Data> {
    if rows.len() > MAX_ROWS {
        return Err(Fault::Range.into());
    }
    let mut settings = Options::default();
    for (name, value) in options {
        if name.iter().copied().eq("weights".encode_utf16()) {
            settings.weights = Some(numbers(value)?);
        } else if name.iter().copied().eq("match".encode_utf16()) {
            let mode = text(value)?;
            if mode.iter().copied().eq("any".encode_utf16()) {
                settings.any = true;
            } else if !mode.iter().copied().eq("all".encode_utf16()) {
                return Err(Error::InvalidOperands);
            }
        } else if name.iter().copied().eq("prefix".encode_utf16()) {
            settings.prefix = match value {
                Data::Scalar(crate::value::ScalarValue::Bool(value)) => *value,
                _ => return Err(Error::InvalidOperands),
            };
        } else {
            return Err(Error::InvalidOperands);
        }
    }

    let mut ids = Vec::with_capacity(rows.len());
    let mut documents = Vec::with_capacity(rows.len());
    for row in rows {
        let Data::Record(row) = row else {
            return Err(Error::InvalidOperands);
        };
        let id = named(row, "id")?;
        text(id)?;
        let Data::Array(fields) = named(row, "fields")? else {
            return Err(Error::InvalidOperands);
        };
        if fields.len() > MAX_FIELDS {
            return Err(Fault::Range.into());
        }
        ids.push(id);
        documents.push(
            fields
                .iter()
                .map(|field| input_text(field, MAX_FIELD_UNITS))
                .collect::<Result<_>>()?,
        );
    }
    let query = input_text(query, MAX_QUERY_UNITS)?;
    let hits = search::search_text(&documents, &query, &settings, fuel)?;
    reserve_projection(
        hits.iter().map(|hit| {
            elements(hit.spans.len())?;
            let body = bytes_add(HIT_BYTES, ids[hit.position].weight()?)?;
            bytes_add(body, hit.spans.len() * SPAN_BYTES)
        }),
        fuel,
    )?;
    let hits = hits
        .into_iter()
        .map(|hit| {
            record([
                ("row", ids[hit.position].clone()),
                ("score", Data::number(hit.score)),
                (
                    "spans",
                    Data::Array(
                        hit.spans
                            .into_iter()
                            .map(|span| {
                                record([
                                    ("field", position(span.field)),
                                    ("start", position(span.start)),
                                    ("end", position(span.end)),
                                ])
                            })
                            .collect(),
                    ),
                ),
            ])
        })
        .collect();
    Ok(Data::Array(hits))
}

fn nearest(
    rows: &[Data],
    target: &Data,
    options: &[(Vec<u16>, Data)],
    fuel: &mut Fuel,
) -> Result<Data> {
    if rows.len() > MAX_ROWS {
        return Err(Fault::Range.into());
    }
    let metric = match options {
        [] => Metric::Cosine,
        [(_, _)] => {
            let name = text(named(options, "metric")?)?;
            if name.iter().copied().eq("cosine".encode_utf16()) {
                Metric::Cosine
            } else if name.iter().copied().eq("euclidean".encode_utf16()) {
                Metric::Euclidean
            } else {
                return Err(Error::InvalidOperands);
            }
        }
        _ => return Err(Error::InvalidOperands),
    };
    if *target == UNDEFINED || matches!(target, Data::Null) {
        return Ok(Data::Array(Vec::new()));
    }
    let target = Vector::new("numbers", &numbers(target)?, fuel)?;
    let prepared = Prepared::new(&target, metric, fuel)?;
    let mut matches = Vec::new();
    for (index, values) in rows.iter().enumerate() {
        if *values == UNDEFINED || matches!(values, Data::Null) {
            continue;
        }
        let row = Vector::new("numbers", &numbers(values)?, fuel)?;
        if let Some(distance) =
            prepared.distance(row.source(), row.components().iter().copied(), fuel)?
        {
            matches.push((index, distance));
        }
    }
    reserve_projection(matches.iter().map(|_| Ok(NEIGHBOR_BYTES)), fuel)?;
    matches.sort_by(|(_, left), (_, right)| left.total_cmp(right));
    Ok(Data::Array(
        matches
            .into_iter()
            .map(|(index, distance)| {
                record([
                    ("row", position(index)),
                    ("distance", Data::number(distance)),
                ])
            })
            .collect(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projection_limits_are_checked_before_reserving_work() {
        let mut budget = Fuel::new(64);
        assert_eq!(
            reserve_projection([Ok(super::super::MAX_VALUE_BYTES)].into_iter(), &mut budget),
            Err(Error::Fault(Fault::Range)),
        );
        assert_eq!(budget.remaining(), 64);
        assert_eq!(
            reserve_projection([Ok(TOKEN_BYTES)].into_iter(), &mut budget),
            Err(Error::Fault(Fault::Fuel)),
        );
        let mut budget = Fuel::new(1_000);
        let output = run("tokenize", vec![Data::text("金")], &mut budget).unwrap();
        assert_eq!(output.weight(), Ok(VALUE_HEADER + TOKEN_BYTES + 2));
        assert!(budget.remaining() <= 1_000 - output.weight().unwrap() as u64);
    }
}
