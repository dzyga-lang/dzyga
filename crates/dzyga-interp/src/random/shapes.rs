//! How a value of each type is made, and for which types it is possible.

use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

use dzyga_ir::{Access, ClassId, ClassKind, FieldId, FuncId, Program, Ty, type_name};

/// How many types to look at: a type can have a bigger one inside without end.
const MAX_TYPES: usize = 300;

/// Everything that is known about the types of the arguments of one function.
pub struct Shapes {
    /// Own `new` of classes.
    news: HashMap<ClassId, FuncId>,
    /// How many types lie inside each other in the smallest value. There is no such value for a
    /// type that is not here.
    heights: HashMap<Ty, usize>,
    /// Functions that run when an object is made.
    pub runs: Vec<FuncId>,
}

/// How an object is made.
pub struct Maker {
    /// Its number in the program itself.
    pub class: ClassId,
    /// The own `new` and its parameters.
    pub new: Option<(FuncId, Vec<Ty>)>,
    /// The fields that `new` can give, or has to give a default value to.
    pub fields: Vec<Made>,
}

pub struct Made {
    pub id: FieldId,
    pub name: Rc<str>,
    pub ty: Ty,
    /// The type of the parameter of the setter if there is one.
    pub given: Ty,
    pub setter: Option<FuncId>,
    pub default: Option<FuncId>,
    /// Whether `new` takes it.
    pub is_open: bool,
}

/// What is needed for a value.
enum Need {
    Nothing,
    All(Vec<Ty>),
    /// One of these lists.
    Any(Vec<Vec<Ty>>),
    Impossible,
}

/// `Int` stands for every `T`.
pub fn with_ints(program: &Program, ty: Ty) -> Ty {
    match ty {
        Ty::Param(_) => Ty::Int,
        ty => program.types.map(ty, &mut |ty| with_ints(program, ty)),
    }
}

pub fn name(program: &Program, ty: Ty) -> String {
    type_name(&program.classes, &program.enums, &program.types, ty)
}

/// Own `new` of all classes.
pub fn news(program: &Program) -> HashMap<ClassId, FuncId> {
    let mut news = HashMap::new();
    for (id, function) in program.functions.iter().enumerate() {
        if let Some(class) = function.class.filter(|_| function.place.is_some())
            && let Some(info) = program.classes.get(class)
            && info.kind == ClassKind::Class
            && function.name.strip_suffix(".self.new") == Some(&*info.name)
        {
            // The function with contracts goes first.
            news.entry(class).or_insert(id);
        }
    }
    news
}

impl Shapes {
    pub fn new(program: &Program, news: &HashMap<ClassId, FuncId>, types: &[Ty]) -> Self {
        let mut shapes = Self {
            news: news.clone(),
            heights: HashMap::new(),
            runs: Vec::new(),
        };
        let mut queue: VecDeque<Ty> = types.iter().copied().collect();
        let mut seen = HashSet::new();
        let mut needs = Vec::new();
        while let Some(ty) = queue.pop_front() {
            if needs.len() == MAX_TYPES {
                break;
            }
            if !seen.insert(ty) {
                continue;
            }
            if let Some(maker) = shapes.maker(program, ty) {
                shapes.runs.extend(maker.new.iter().map(|(new, _)| *new));
                for field in maker.fields {
                    queue.extend([field.ty, field.given]);
                    shapes
                        .runs
                        .extend(field.default.iter().chain(&field.setter));
                }
            }
            let need = shapes.need(program, ty);
            queue.extend(program.types.inside(ty));
            match &need {
                Need::All(types) => queue.extend(types),
                Need::Any(lists) => queue.extend(lists.iter().flatten()),
                Need::Nothing | Need::Impossible => {}
            }
            needs.push((ty, need));
        }
        // A type that needs itself never gets a height.
        loop {
            let mut found = Vec::new();
            for (ty, need) in &needs {
                if !shapes.heights.contains_key(ty)
                    && let Some(height) = shapes.height_of(need)
                {
                    found.push((*ty, height));
                }
            }
            if found.is_empty() {
                return shapes;
            }
            shapes.heights.extend(found);
        }
    }

    fn height_of(&self, need: &Need) -> Option<usize> {
        match need {
            Need::Nothing => Some(0),
            Need::Impossible => None,
            Need::All(types) => self.height_of_all(types),
            Need::Any(lists) => {
                let heights = lists.iter().filter_map(|types| self.height_of_all(types));
                heights.min()
            }
        }
    }

    /// `None` if one of these types has no values.
    pub fn height_of_all(&self, types: &[Ty]) -> Option<usize> {
        let heights = types.iter().map(|ty| self.heights.get(ty).copied());
        let heights: Option<Vec<usize>> = heights.collect();
        Some(1 + heights?.into_iter().max().unwrap_or(0))
    }

    pub fn is_possible(&self, ty: Ty) -> bool {
        self.heights.contains_key(&ty)
    }

    fn need(&self, program: &Program, ty: Ty) -> Need {
        match ty {
            Ty::Int | Ty::Float | Ty::Bool | Ty::Nil | Ty::Text | Ty::Symbol | Ty::Range => {
                Need::Nothing
            }
            // There is always `nil` or an empty one.
            Ty::Array(_) | Ty::Hash(_) | Ty::Set(_) | Ty::Optional(_) => Need::Nothing,
            Ty::Tuple(id) => Need::All(program.types.parts(id).to_vec()),
            Ty::Enum(id) => {
                let variants = program.enums[id].variants.iter();
                Need::Any(variants.map(|one| one.types.clone()).collect())
            }
            Ty::Mixin(_) => {
                let found = self.with_mixin(program, ty);
                Need::Any(found.into_iter().map(|ty| vec![ty]).collect())
            }
            Ty::Class(_) | Ty::Struct(_) => match self.maker(program, ty) {
                Some(maker) => {
                    let mut types = maker.new.map_or(Vec::new(), |(_, params)| params);
                    let fields = maker.fields.iter();
                    let fields = fields.filter(|field| field.default.is_none());
                    types.extend(fields.map(|field| field.given));
                    Need::All(types)
                }
                None => Need::Impossible,
            },
            _ => Need::Impossible,
        }
    }

    /// Types whose values fit a place for this mixin.
    pub fn with_mixin(&self, program: &Program, ty: Ty) -> Vec<Ty> {
        let Ty::Mixin(mixin) = ty else {
            return Vec::new();
        };
        let info = &program.classes[mixin];
        if info.is_comparable() {
            return vec![Ty::Int];
        }
        if info.is_enumerable() {
            return vec![program.types.array(Ty::Int)];
        }
        let all = program.classes.iter().enumerate();
        let fitting = all.filter(|(id, class)| {
            class.has_objects() && !class.group && program.inherits(*id, mixin)
        });
        let types = fitting.filter_map(|(id, class)| match class.kind {
            ClassKind::Class => Some(Ty::Class(id)),
            ClassKind::Struct => Some(Ty::Struct(id)),
            _ => None,
        });
        types.map(|ty| with_ints(program, ty)).collect()
    }

    /// `None` if this is not a class or a struct that `new` makes.
    pub fn maker(&self, program: &Program, ty: Ty) -> Option<Maker> {
        let (Ty::Class(id) | Ty::Struct(id)) = ty else {
            return None;
        };
        let class = &program.classes[id];
        let is_ordinary = matches!(class.kind, ClassKind::Class | ClassKind::Struct);
        if !is_ordinary || !class.has_objects() || class.group || class.is_config {
            return None;
        }
        let base = program.types.base(id);
        let mut line = std::iter::successors(Some(base), |id| program.classes[*id].parent);
        let above = line.find_map(|id| Some((id, *self.news.get(&id)?)));
        let new = above.map(|(_, new)| {
            let function = &program.functions[new];
            // The first one is hidden.
            let params = function.vars[..function.params].iter().skip(1);
            let params = params.map(|var| with_ints(program, var.ty));
            (new, params.collect())
        });
        let first = above.map_or(0, |(id, _)| program.classes[id].fields.len());
        let fields = class.fields.iter().enumerate().skip(first);
        let fields = fields.filter(|(_, field)| field.lazy.is_none());
        let fields = fields.map(|(id, field)| {
            let setter = class.setter(&field.name);
            let takes = setter.and_then(|setter| setter.params.first());
            let ty = with_ints(program, field.ty);
            Made {
                id,
                name: field.name.clone(),
                ty,
                given: takes.map_or(ty, |param| with_ints(program, param.ty)),
                setter: setter.map(|setter| setter.func),
                default: field.default,
                is_open: field.access != Access::Private || field.default.is_none(),
            }
        });
        Some(Maker {
            class: base,
            new,
            fields: fields.collect(),
        })
    }

    /// The type because of which there are no arguments of the type `ty`.
    pub fn obstacle(&self, program: &Program, ty: Ty) -> Option<Ty> {
        let mut queue = VecDeque::from([ty]);
        let mut seen = HashSet::new();
        while let Some(ty) = queue.pop_front() {
            if !seen.insert(ty) {
                continue;
            }
            // An array that is always empty checks nothing.
            let inside = match ty {
                Ty::Tuple(_) => Vec::new(),
                ty => program.types.inside(ty),
            };
            if self.is_possible(ty) {
                queue.extend(inside);
                continue;
            }
            match self.need(program, ty) {
                Need::All(types) => queue.extend(types),
                Need::Any(lists) if !lists.is_empty() => queue.extend(lists.into_iter().flatten()),
                _ => return Some(ty),
            }
        }
        (!self.is_possible(ty)).then_some(ty)
    }
}
