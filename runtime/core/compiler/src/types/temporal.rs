//! The part of the standard `Temporal` object that a pattern can use.
//!
//! A plan holds the plain value behind each object, and `dates.ts` has a
//! function for every member of [`MEMBERS`].

use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Temporal {
    Instant,
    PlainDate,
    PlainDateTime,
    ZonedDateTime,
}

use Temporal::{Instant, PlainDate, PlainDateTime, ZonedDateTime};

/// Each member with its parameters and its result, in the letters of [`ty`]. A
/// property has no parentheses. A dot before the name marks a function of the
/// constructor.
const MEMBERS: &[(Temporal, &str)] = &[
    (Instant, ".from(s)i"),
    (Instant, ".fromEpochMilliseconds(n)i"),
    (Instant, ".compare(ii)n"),
    (Instant, "epochMilliseconds n"),
    (Instant, "equals(i)b"),
    (Instant, "add(t)i"),
    (Instant, "subtract(t)i"),
    (Instant, "toString()s"),
    (Instant, "toZonedDateTimeISO(s)z"),
    (PlainDate, ".from(s)d"),
    (PlainDate, ".new(nnn)d"),
    (PlainDate, ".compare(dd)n"),
    (PlainDate, "year n"),
    (PlainDate, "month n"),
    (PlainDate, "day n"),
    (PlainDate, "dayOfWeek n"),
    (PlainDate, "daysInMonth n"),
    (PlainDate, "equals(d)b"),
    (PlainDate, "add(c)d"),
    (PlainDate, "subtract(c)d"),
    (PlainDate, "until(d)u"),
    (PlainDate, "since(d)u"),
    (PlainDate, "toString()s"),
    (PlainDate, "toPlainDateTime()l"),
    (PlainDate, "toZonedDateTime(s)z"),
    (PlainDateTime, ".from(s)l"),
    (PlainDateTime, ".new(nnnNNNN)l"),
    (PlainDateTime, ".compare(ll)n"),
    (PlainDateTime, "year n"),
    (PlainDateTime, "month n"),
    (PlainDateTime, "day n"),
    (PlainDateTime, "dayOfWeek n"),
    (PlainDateTime, "daysInMonth n"),
    (PlainDateTime, "hour n"),
    (PlainDateTime, "minute n"),
    (PlainDateTime, "second n"),
    (PlainDateTime, "millisecond n"),
    (PlainDateTime, "equals(l)b"),
    (PlainDateTime, "add(a)l"),
    (PlainDateTime, "subtract(a)l"),
    (PlainDateTime, "toString()s"),
    (PlainDateTime, "toPlainDate()d"),
    (PlainDateTime, "toZonedDateTime(s)z"),
    (ZonedDateTime, ".from(s)z"),
    (ZonedDateTime, ".compare(zz)n"),
    (ZonedDateTime, "epochMilliseconds n"),
    (ZonedDateTime, "timeZoneId s"),
    (ZonedDateTime, "offset s"),
    (ZonedDateTime, "year n"),
    (ZonedDateTime, "month n"),
    (ZonedDateTime, "day n"),
    (ZonedDateTime, "dayOfWeek n"),
    (ZonedDateTime, "daysInMonth n"),
    (ZonedDateTime, "hour n"),
    (ZonedDateTime, "minute n"),
    (ZonedDateTime, "second n"),
    (ZonedDateTime, "millisecond n"),
    (ZonedDateTime, "add(a)z"),
    (ZonedDateTime, "subtract(a)z"),
    (ZonedDateTime, "startOfDay()z"),
    (ZonedDateTime, "withTimeZone(s)z"),
    (ZonedDateTime, "toString()s"),
    (ZonedDateTime, "toInstant()i"),
    (ZonedDateTime, "toPlainDate()d"),
    (ZonedDateTime, "toPlainDateTime()l"),
];

const DAYS: [&str; 4] = ["years", "months", "weeks", "days"];
const TIME: [&str; 4] = ["hours", "minutes", "seconds", "milliseconds"];

/// The type that a letter of a signature stands for.
fn ty(letter: char) -> Ty {
    let parts = |names: &[&str]| {
        let field = |name: &&str| ((*name).to_owned(), Field::new(T::Number.optional()));
        T::Record(Rc::new(names.iter().map(field).collect()))
    };
    match letter {
        'b' => T::Bool,
        'n' => T::Number,
        'N' => T::Number.optional(),
        's' => T::String,
        'i' => T::Temporal(Instant),
        'd' => T::Temporal(PlainDate),
        'l' => T::Temporal(PlainDateTime),
        'z' => T::Temporal(ZonedDateTime),
        'c' => parts(&DAYS),
        't' => parts(&TIME),
        'a' => parts(&[DAYS, TIME].concat()),
        'u' => T::record([("days", T::Number)]),
        _ => unreachable!("a letter of a signature"),
    }
}

/// A call of a function of `dates.ts`, or a property that one computes.
#[derive(Clone, Debug)]
pub(crate) struct DateUse<'a> {
    pub function: String,
    /// The object comes first. For a property, it is not among them.
    pub arguments: Vec<&'a Expression<'a>>,
    pub parameters: Vec<Ty>,
    pub result: Ty,
}

impl DateUse<'_> {
    pub(super) fn property(object: Ty, member: Member) -> Self {
        Self {
            function: member.function,
            arguments: vec![],
            parameters: vec![object],
            result: member.result,
        }
    }
}

/// What a member of `Temporal` takes and gives.
pub(crate) struct Member {
    /// The function of `dates.ts`.
    pub function: String,
    /// Absent for a property.
    pub parameters: Option<Vec<Ty>>,
    pub result: Ty,
}

impl Ty {
    /// The type with every value of `Temporal` as the plan holds it. A row or a
    /// reference keeps its name and is not looked into.
    pub(crate) fn undated(&self) -> Self {
        match self {
            T::Temporal(kind) => kind.plain(),
            T::Record(fields) => {
                let mut fields = Fields::clone(fields);
                for field in fields.values_mut() {
                    field.ty = field.ty.undated();
                }
                T::Record(fields.into())
            }
            T::Tuple(items) => T::Tuple(items.iter().map(Self::undated).collect::<Vec<_>>().into()),
            T::Union(items) => T::Union(items.iter().map(Self::undated).collect::<Vec<_>>().into()),
            T::Array(ty, mode) => T::Array(ty.undated().into(), *mode),
            T::Optional(ty) => T::Optional(ty.undated().into()),
            T::Nullable(ty) => T::Nullable(ty.undated().into()),
            ty => ty.clone(),
        }
    }
}

impl Temporal {
    const ALL: [Self; 4] = [Instant, PlainDate, PlainDateTime, ZonedDateTime];

    pub fn name(self) -> &'static str {
        match self {
            Instant => "Instant",
            PlainDate => "PlainDate",
            PlainDateTime => "PlainDateTime",
            ZonedDateTime => "ZonedDateTime",
        }
    }

    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }

    /// The type of the value that a plan holds.
    pub fn plain(self) -> Ty {
        match self {
            ZonedDateTime => T::record([("instant", T::Number), ("zone", T::String)]),
            _ => T::Number,
        }
    }

    /// Finds a member of a value, or with a dot before its name, one of the
    /// constructor.
    pub fn member(self, name: &str) -> Option<Member> {
        MEMBERS.iter().find_map(|&(kind, signature)| {
            let (found, rest) = signature.split_at(signature.find(['(', ' '])?);
            if kind != self || found != name {
                return None;
            }
            let (parameters, result) = match rest.strip_prefix('(') {
                Some(rest) => {
                    let (parameters, result) = rest.split_once(')')?;
                    (Some(parameters.chars().map(ty).collect()), result)
                }
                None => (None, &rest[1..]),
            };
            Some(Member {
                function: format!("{}_{}", self.name(), found.trim_start_matches('.')),
                parameters,
                result: ty(result.chars().next()?),
            })
        })
    }
}

impl<'a> Checker<'a, '_> {
    /// Checks a call of a method, or with a dot before its name, one of a
    /// function of the constructor.
    pub(super) fn temporal(
        &mut self,
        kind: Temporal,
        name: &str,
        receiver: Option<&'a Expression<'a>>,
        args: &[&'a Expression<'a>],
        s: Span,
    ) -> Result<Ty> {
        let Some(Member {
            function,
            parameters: Some(mut parameters),
            result,
        }) = kind.member(name)
        else {
            return Err(self.error(s, &kind.unknown(name)));
        };
        let required = parameters.iter().filter(|ty| !matches!(ty, T::Optional(_)));
        if args.len() < required.count() || args.len() > parameters.len() {
            return Err(self.error(s, "wrong number of arguments"));
        }
        for (x, ty) in args.iter().zip(&parameters) {
            let found = self.checked(x, ty)?;
            // `Temporal` reads every unit of a duration, so none can be lost.
            if let Some(units) = ty.fields() {
                let mut names = found.fields().into_iter().flat_map(|found| found.keys());
                let wrong = match names.clone().find(|unit| !units.contains_key(*unit)) {
                    Some(unit) => format!("`{unit}` has no effect here"),
                    None if found.fields().is_none() => "Write one duration, not a choice".into(),
                    None if names.next().is_none() => "This duration is empty".into(),
                    None => continue,
                };
                let units: Vec<_> = units.keys().map(String::as_str).collect();
                return Err(self.error(
                    x.span(),
                    &format!(
                        "{wrong}. A duration for Temporal.{} has {}",
                        kind.name(),
                        units.join(", ")
                    ),
                ));
            }
        }
        // The functions of `dates.ts` share one type of duration.
        for parameter in &mut parameters {
            if matches!(parameter, T::Record(_)) {
                *parameter = ty('a');
            }
        }
        let mut arguments = args.to_vec();
        if let Some(receiver) = receiver {
            arguments.insert(0, receiver);
            parameters.insert(0, T::Temporal(kind));
        }
        self.facts.dates.insert(
            (self.file.clone(), s.start, s.end),
            DateUse {
                function,
                arguments,
                parameters,
                result: result.clone(),
            },
        );
        Ok(result)
    }
}

/// Why `Temporal` does not have a member here.
pub(super) fn missing(name: &str) -> String {
    let instead = match name {
        "Now" => {
            ". A handler reads the time of its event with \
             `Temporal.Instant.fromEpochMilliseconds(context.time * 1000)`, and a view the \
             start of a period with `time({ minutes: 15 })`"
        }
        "Duration" => ". Write a duration as a record, such as `{ days: 1 }`",
        _ => "",
    };
    format!("Temporal has no `{name}` in a pattern{instead}")
}

impl Temporal {
    /// Why a value cannot be a condition. The plan's number can be zero.
    pub(super) fn always_true(self) -> String {
        format!(
            "a value of Temporal.{} is always true. Compare one that can be absent with \
             `undefined`",
            self.name()
        )
    }

    /// Why an operator cannot take two values.
    pub(super) fn operator(self, op: &str) -> String {
        let name = self.name();
        let instead = match (op, self) {
            ("-", Instant | ZonedDateTime) => "Subtract their `epochMilliseconds`".into(),
            ("-", PlainDate) => "Use `until` or `since`".into(),
            ("===" | "!==", Instant | PlainDate | PlainDateTime) => {
                format!("Use `equals` or `Temporal.{name}.compare`")
            }
            _ => format!("Use `Temporal.{name}.compare` to order them"),
        };
        format!("`{op}` cannot use two values of Temporal.{name}. {instead}")
    }

    /// Why a view, a template or JSON cannot take a value as it is.
    pub(super) fn text(self) -> String {
        format!(
            "Write the text of a value of Temporal.{} with `toString()`, or put one together \
             from its parts",
            self.name()
        )
    }

    /// Why a method of an array that compares or writes its elements refuses
    /// these.
    pub(super) fn in_array(self, method: &str) -> String {
        let instead = match method {
            "sort" | "toSorted" => format!(
                "`{method}((a, b) => Temporal.{}.compare(a, b))`",
                self.name()
            ),
            "join" => "`map` with `toString()` first".into(),
            _ => "`some` with `equals`".into(),
        };
        format!(
            "`{method}` cannot use values of Temporal.{}. Use {instead}",
            self.name()
        )
    }

    /// Why a member does not exist here, with what to write instead.
    pub(super) fn unknown(self, name: &str) -> String {
        let name = name.trim_start_matches('.');
        let instead = match name {
            "toLocaleString" => ". Put the text together from `year`, `month` and `day`",
            _ => "",
        };
        format!(
            "Temporal.{} has no `{name}` in a pattern{instead}",
            self.name()
        )
    }
}
