//! An own `new`: `super` in it creates the object, maybe of a subclass that called this `new`.

use std::rc::Rc;

use dzyga_ir::{ClassId, FieldId, Function, Known, Program, VarId};

use crate::boundary;
use crate::fault::Fault;
use crate::json::{Building, Unfinished};
use crate::renew;
use crate::run::Called;
use crate::tags;
use crate::value::{Object, Value};

/// The code that creates an object.
pub struct Maker<'a> {
    pub program: &'a Program,
    pub function: &'a Function,
    pub env: Option<&'a Known>,
    pub vars: &'a [Value],
    pub is_dynamic: bool,
    pub target: VarId,
}

impl Maker<'_> {
    /// An empty object. `seed` is the hidden parameter of `new`: if a subclass has passed it, it
    /// knows the class better.
    fn object(&self, class: ClassId, seed: Option<VarId>) -> (Rc<Object>, Option<&Rc<Object>>) {
        let seed = seed.map(|seed| &self.vars[seed]);
        let seed = seed.filter(|seed| !matches!(seed, Value::Nil));
        let seed = seed.map(Value::as_object);
        let (class, ty) = match seed {
            Some(seed) => (seed.class, seed.ty),
            None => {
                let ty = tags::of_new(self.program, self.function, self.target, class, self.env);
                (class, ty)
            }
        };
        (renew::note(Object::new(self.program, class, ty)), seed)
    }

    /// The values of fields, those from the code go first.
    fn values(
        &self,
        object: &Rc<Object>,
        seed: Option<&Rc<Object>>,
        given: &[(FieldId, VarId)],
    ) -> Result<Vec<Option<Value>>, Fault> {
        let count = self.program.classes[object.class].fields.len();
        let values = (0..count).map(|field| seed?.value(field));
        let mut values: Vec<Option<Value>> = values.collect();
        for (field, value) in given {
            let value = self.vars[*value].clone();
            if self.program.has_boundary && self.is_dynamic {
                self.check(object, *field, &value)?;
            }
            values[*field] = Some(value);
        }
        Ok(values)
    }

    /// Ordinary code will give this value to the field, and it checks nothing at run time.
    fn check(&self, object: &Rc<Object>, field: FieldId, value: &Value) -> Result<(), Fault> {
        let class = &self.program.classes[object.class];
        match class.setter(&class.fields[field].name) {
            None => boundary::check_field(self.program, object, field, value),
            Some(setter) => {
                let args = [Value::Object(object.clone()), value.clone()];
                boundary::check_args(self.program, setter.func, &args, None)
            }
        }
    }

    /// See `InstrKind::Seed`.
    pub fn seed(
        &self,
        class: ClassId,
        from: Option<VarId>,
        given: &[(FieldId, VarId)],
    ) -> Result<Value, Fault> {
        let (object, from) = self.object(class, from);
        let values = self.values(&object, from, given)?;
        for (field, value) in values.into_iter().enumerate() {
            if let Some(value) = value {
                object.set(field, value);
            }
        }
        Ok(Value::Object(object))
    }

    /// See `InstrKind::Spawn`. Gives a new actor and values for some of its fields.
    pub fn spawn(
        &self,
        class: ClassId,
        given: &[(FieldId, VarId)],
    ) -> Result<(Rc<Object>, Vec<Option<Value>>), Fault> {
        let (object, _) = self.object(class, None);
        let values = self.values(&object, None, given)?;
        Ok((object, values))
    }

    /// See `InstrKind::Build`.
    pub fn build(
        &self,
        class: ClassId,
        seed: VarId,
        given: &[(FieldId, VarId)],
    ) -> Result<Called, Fault> {
        let (object, seed) = self.object(class, Some(seed));
        let values = self.values(&object, seed, given)?;
        Building::object(Unfinished::in_new(self.program, object, values)).start(self.program)
    }
}
