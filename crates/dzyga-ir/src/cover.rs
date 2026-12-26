//! Which values the `in` branches take. It is a table: a row is a branch, a column is a value. We
//! split the first column by what can be there and look at the other columns of each part.

use crate::ir::inherits;
use crate::{ClassId, Classes, Enums, FieldId, Ty, Types};

/// How many steps one question to all the branches together can take. Real branches need tens, but
/// the number of steps can double with each column.
pub const MAX_STEPS: usize = 100_000;
/// Columns can come from inside each other, and each one takes the stack.
const MAX_DEPTH: usize = 500;
/// A long table makes a step slower.
const CELLS_IN_STEP: usize = 32;

/// The values a pattern takes, all of them are of the type of its place.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Any,
    /// An empty range or `nil` where it cannot be.
    Nothing,
    Either(Vec<Shape>),
    Nil,
    Bool(bool),
    /// From the first number to the last one, both are included.
    Int(i64, i64),
    /// A string, a symbol or `Float`: there are infinitely many of them, so only equal ones matter.
    Key(String),
    Variant(usize, Vec<Shape>),
    /// An object of this class or of its subclass.
    Object(ClassId),
    /// The fields from the pattern: their types and shapes.
    Struct(ClassId, Vec<(FieldId, Ty, Shape)>),
}

impl Shape {
    pub fn takes_nil(&self) -> bool {
        match self {
            Self::Any | Self::Nil => true,
            Self::Either(shapes) => shapes.iter().any(Self::takes_nil),
            _ => false,
        }
    }

    /// Whether it is clear at once that no value fits both.
    pub fn is_apart(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Any | Self::Either(_), _) | (_, Self::Any | Self::Either(_)) => false,
            (Self::Int(first, last), Self::Int(from, to)) => last < from || to < first,
            (Self::Bool(one), Self::Bool(two)) => one != two,
            (Self::Key(one), Self::Key(two)) => one != two,
            (Self::Variant(one, _), Self::Variant(two, _)) => one != two,
            (one, two) => (*one == Self::Nil) != (*two == Self::Nil),
        }
    }
}

/// There is no answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    TooLong,
    UnknownType,
}

pub struct Cover<'a> {
    pub classes: &'a Classes,
    pub enums: &'a Enums,
    pub types: &'a Types,
    pub steps: &'a mut usize,
}

type Row<'s> = Vec<&'s Shape>;
type Found = Result<Option<Vec<String>>, Stop>;

const ANY: &Shape = &Shape::Any;

impl Cover<'_> {
    /// An example of values that `query` takes and none of `rows` does, as they are written in a
    /// branch.
    pub fn missing<'s>(&mut self, rows: &[Row<'s>], query: Row<'s>, columns: Vec<Ty>) -> Found {
        // The first column is the last one here: it is easier to take away.
        let turned = |row: &Row<'s>| row.iter().rev().copied().collect();
        let rows = rows.iter().map(turned).collect();
        let columns = columns.into_iter().rev().collect();
        let found = self.find(rows, turned(&query), columns, 0)?;
        Ok(found.map(|mut values| {
            values.reverse();
            values
        }))
    }

    fn find<'s>(
        &mut self,
        rows: Vec<Row<'s>>,
        mut query: Row<'s>,
        mut columns: Vec<Ty>,
        depth: usize,
    ) -> Found {
        let price = 1 + rows.len() * columns.len() / CELLS_IN_STEP;
        if *self.steps < price || depth > MAX_DEPTH {
            *self.steps = 0;
            return Err(Stop::TooLong);
        }
        *self.steps -= price;
        let mut rows = split_either(rows);

        // Columns where nobody looks at the value.
        let mut skipped = 0;
        while query.last().is_some_and(|shape| **shape == Shape::Any)
            && rows.iter().all(|row| row.last() == Some(&ANY))
        {
            query.pop();
            columns.pop();
            for row in &mut rows {
                row.pop();
            }
            rows = split_either(rows);
            skipped += 1;
        }
        let found = self.find_here(rows, query, columns, depth)?;
        Ok(found.map(|mut values| {
            values.extend(vec!["_".to_string(); skipped]);
            values
        }))
    }

    /// The first column has something to look at.
    fn find_here<'s>(
        &mut self,
        rows: Vec<Row<'s>>,
        mut query: Row<'s>,
        mut columns: Vec<Ty>,
        depth: usize,
    ) -> Found {
        let (Some(ty), Some(asked)) = (columns.pop(), query.pop()) else {
            return Ok(rows.is_empty().then(Vec::new));
        };
        if let Shape::Either(shapes) = asked {
            for shape in shapes {
                let (mut query, mut columns) = (query.clone(), columns.clone());
                query.push(shape);
                columns.push(ty);
                let found = self.find(rows.clone(), query, columns, depth + 1)?;
                if found.is_some() {
                    return Ok(found);
                }
            }
            return Ok(None);
        }

        if let Ty::Optional(_) = ty {
            if *asked != Shape::Nil {
                let inside =
                    |row: &&Row| **row.last().expect("a row has this column") != Shape::Nil;
                let rows = rows.iter().filter(inside).cloned().collect();
                let (mut query, mut columns) = (query.clone(), columns.clone());
                query.push(asked);
                columns.push(self.types.without_nil(ty));
                let found = self.find(rows, query, columns, depth + 1)?;
                if found.is_some() {
                    return Ok(found);
                }
            }
            if !matches!(asked, Shape::Any | Shape::Nil) {
                return Ok(None);
            }
            let nil = Part {
                name: "nil".into(),
                kind: Kind::Nil,
            };
            return self.find_in(&nil, &rows, asked, &query, &columns, depth);
        }

        let heads = rows.iter().filter_map(|row| row.last().copied());
        for part in self.parts(ty, asked, heads)? {
            let found = self.find_in(&part, &rows, asked, &query, &columns, depth)?;
            if found.is_some() {
                return Ok(found);
            }
        }
        Ok(None)
    }

    /// Looks only at the values of this part. Its data become new columns.
    fn find_in<'s>(
        &mut self,
        part: &Part,
        rows: &[Row<'s>],
        asked: &'s Shape,
        query: &Row<'s>,
        columns: &[Ty],
        depth: usize,
    ) -> Found {
        let data = part.columns();
        let Some(mut inner) = self.inside(part, asked) else {
            return Ok(None);
        };
        let take = |row: &Row<'s>| {
            let (first, rest) = row.split_last().expect("a row has this column");
            let mut data = self.inside(part, first)?;
            data.splice(0..0, rest.iter().copied());
            Some(data)
        };
        let rows = rows.iter().filter_map(take).collect();
        inner.splice(0..0, query.iter().copied());
        let all = columns.iter().chain(data.iter().rev()).copied().collect();
        let Some(mut values) = self.find(rows, inner, all, depth + 1)? else {
            return Ok(None);
        };
        let mut data = values.split_off(columns.len());
        data.reverse();
        values.push(part.text(&data));
        Ok(Some(values))
    }

    /// The parts of the column that have something from the query.
    fn parts<'s>(
        &self,
        ty: Ty,
        asked: &'s Shape,
        rows: impl Iterator<Item = &'s Shape>,
    ) -> Result<Vec<Part>, Stop> {
        let part = |name: String, kind| Part { name, kind };
        Ok(match ty {
            Ty::Nil => vec![part("nil".into(), Kind::Nil)],
            Ty::Bool => [true, false]
                .map(|value| part(value.to_string(), Kind::Bool(value)))
                .into(),
            Ty::Int => {
                let (first, last) = match asked {
                    Shape::Int(first, last) => (*first, *last),
                    _ => (i64::MIN, i64::MAX),
                };
                let segments = segments(first, last, rows);
                let text = |first, last| closest_to_zero(first, last).to_string();
                segments
                    .into_iter()
                    .map(|(first, last)| part(text(first, last), Kind::Int(first, last)))
                    .collect()
            }
            Ty::Enum(id) => {
                let variants = self.enums[id].variants.iter().enumerate();
                let variants = variants.map(|(id, variant)| {
                    let kind = Kind::Variant(id, variant.types.clone());
                    part(format!(":{}", variant.name), kind)
                });
                variants.collect()
            }
            // An object can be of the class itself, and so can one of each subclass from the
            // branches. Other subclasses are the same as their parents.
            // The same for a mixin: a value of a type that is not in the branches is a separate part.
            Ty::Class(id) | Ty::Mixin(id) | Ty::Error(Some(id)) => {
                let id = self.types.base(id);
                let shapes: Vec<&Shape> = rows.chain([asked]).collect();
                let mut found = vec![id];
                for shape in &shapes {
                    let named = match shape {
                        Shape::Object(class) | Shape::Struct(class, _) => *class,
                        _ => continue,
                    };
                    let real = 0..self.classes.len();
                    let is_real = |id: &ClassId| self.classes[*id].has_objects();
                    // Only a type can have several mixins at once.
                    let is_mixin = [id, named].iter().any(|id| !is_real(id));
                    let types = real.filter(|id| is_mixin && is_real(id));
                    for class in [named].into_iter().chain(types) {
                        if !found.contains(&class)
                            && inherits(self.classes, class, id)
                            && inherits(self.classes, class, named)
                        {
                            found.push(class);
                        }
                    }
                }
                let parts = found.into_iter().map(|id| {
                    let about = &self.classes[id];
                    if about.is_struct() && about.has_objects() {
                        self.struct_part(id, &shapes)
                    } else {
                        part(format!("_ : {}", about.name), Kind::Object(id))
                    }
                });
                parts.collect()
            }
            Ty::Struct(id) => {
                let shapes: Vec<&Shape> = rows.chain([asked]).collect();
                vec![self.struct_part(self.types.base(id), &shapes)]
            }
            ty if !ty.is_known() => return Err(Stop::UnknownType),
            // There is always one more value besides those from the branches.
            _ => {
                let key = match asked {
                    Shape::Key(key) => Some(key.clone()),
                    _ => None,
                };
                vec![part("_".into(), Kind::Key(key))]
            }
        })
    }

    /// All values of this struct together with the fields that somebody looks at.
    fn struct_part(&self, id: ClassId, shapes: &[&Shape]) -> Part {
        let mut fields = Vec::new();
        for shape in shapes {
            if let Shape::Struct(class, known) = shape
                && *class == id
            {
                fields.extend(known.iter().map(|(field, ty, _)| (*field, *ty)));
            }
        }
        fields.sort_by_key(|(field, _)| *field);
        fields.dedup_by_key(|(field, _)| *field);
        let about = &self.classes[id];
        let fields = fields.into_iter();
        let label = |id: FieldId| match about.is_wrapper {
            true => String::new(),
            false => format!("{}: ", about.fields[id].name),
        };
        let fields = fields.map(|(id, ty)| (id, label(id), ty));
        Part {
            name: about.name.to_string(),
            kind: Kind::Struct(id, fields.collect()),
        }
    }

    /// What the pattern says about the data of this part. `None` if it does not take this part.
    fn inside<'s>(&self, part: &Part, shape: &'s Shape) -> Option<Row<'s>> {
        let takes = match (&part.kind, shape) {
            (Kind::Variant(id, _), Shape::Variant(known, data)) => {
                return (id == known).then(|| data.iter().rev().collect());
            }
            (Kind::Struct(id, _), Shape::Struct(class, _)) if id != class => return None,
            (Kind::Struct(_, fields), Shape::Struct(_, known)) => {
                let of = |id: FieldId| known.iter().find(|(field, ..)| *field == id);
                let fields = fields.iter().rev();
                let shapes = fields.map(|(id, ..)| of(*id).map_or(ANY, |(.., shape)| shape));
                return Some(shapes.collect());
            }
            (_, Shape::Any) => true,
            (Kind::Nil, Shape::Nil) => true,
            (Kind::Bool(value), Shape::Bool(known)) => value == known,
            (Kind::Int(first, last), Shape::Int(from, to)) => from <= first && last <= to,
            (Kind::Object(id) | Kind::Struct(id, _), Shape::Object(known)) => {
                inherits(self.classes, *id, *known)
            }
            (Kind::Key(key), Shape::Key(known)) => key.as_ref() == Some(known),
            _ => false,
        };
        takes.then(|| vec![ANY; part.columns().len()])
    }
}

/// Values that differ only in their data.
struct Part {
    name: String,
    kind: Kind,
}

enum Kind {
    Nil,
    Bool(bool),
    Int(i64, i64),
    Variant(usize, Vec<Ty>),
    /// An object of exactly this class.
    Object(ClassId),
    /// The fields somebody looks at: their names and types.
    /// The text is what stands before the pattern: `x: `.
    Struct(ClassId, Vec<(FieldId, String, Ty)>),
    /// `None` is any value that is not in the branches.
    Key(Option<String>),
}

impl Part {
    fn columns(&self) -> Vec<Ty> {
        match &self.kind {
            Kind::Variant(_, types) => types.clone(),
            Kind::Struct(_, fields) => fields.iter().map(|(.., ty)| *ty).collect(),
            _ => Vec::new(),
        }
    }

    fn text(&self, data: &[String]) -> String {
        let name = &self.name;
        match &self.kind {
            Kind::Struct(_, fields) => {
                let fields = fields.iter().zip(data);
                let fields = fields.map(|((_, label, _), value)| format!("{label}{value}"));
                format!("{name}({})", fields.collect::<Vec<_>>().join(", "))
            }
            _ if data.is_empty() => name.clone(),
            _ => format!("{name}({})", data.join(", ")),
        }
    }
}

/// Makes `a | b` in the first column two rows and drops the rows that take nothing.
fn split_either(rows: Vec<Row>) -> Vec<Row> {
    let is_simple = |row: &Row| !matches!(row.last(), Some(Shape::Either(_) | Shape::Nothing));
    if rows.iter().all(is_simple) {
        return rows;
    }
    let mut split = Vec::new();
    for row in rows {
        match row.split_last() {
            Some((Shape::Nothing, _)) => {}
            Some((Shape::Either(shapes), rest)) => {
                let with = |shape| rest.iter().copied().chain([shape]).collect();
                split.extend(split_either(shapes.iter().map(with).collect()));
            }
            _ => split.push(row),
        }
    }
    split
}

/// Parts of the numbers from `first` to `last` that each branch takes entirely or not at all.
fn segments<'s>(first: i64, last: i64, rows: impl Iterator<Item = &'s Shape>) -> Vec<(i64, i64)> {
    // Where each part starts.
    let mut starts = vec![first];
    for shape in rows {
        if let Shape::Int(from, to) = shape {
            let after = to.checked_add(1);
            let inside = [Some(*from), after].into_iter().flatten();
            starts.extend(inside.filter(|start| (first..=last).contains(start)));
        }
    }
    starts.sort_unstable();
    starts.dedup();
    let ends = starts[1..].iter().map(|start| start - 1).chain([last]);
    let mut parts: Vec<_> = starts.iter().copied().zip(ends).collect();
    // The example should be as simple as possible.
    parts.sort_by_key(|(first, last)| {
        let example = closest_to_zero(*first, *last);
        (example.unsigned_abs(), example < 0)
    });
    parts
}

fn closest_to_zero(first: i64, last: i64) -> i64 {
    0.clamp(first, last)
}
