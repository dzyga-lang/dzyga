//! Диапазон целых чисел: `1..3`, `1...3`, `1..` без конца и `..3` без начала.

use std::cmp::Ordering;
use std::fmt;
use std::rc::Rc;

use crate::ops::{Outcome, int_with_float};
use crate::value::Value;

/// Равны диапазоны с одинаковой записью, а не с одинаковыми числами.
#[derive(Debug, PartialEq, Eq, Hash)]
pub struct Range {
    /// `None` у `..3`
    pub start: Option<i64>,
    /// `None` у `1..`
    pub end: Option<i64>,
    /// `1...3`
    pub exclusive: bool,
}

impl fmt::Display for Range {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let dots = if self.exclusive { "..." } else { ".." };
        let bound = |bound: Option<i64>| bound.map_or(String::new(), |bound| bound.to_string());
        write!(f, "{}{dots}{}", bound(self.start), bound(self.end))
    }
}

impl Range {
    /// Границы уже проверил `Bound`.
    pub fn value(start: Option<&Value>, end: Option<&Value>, exclusive: bool) -> Value {
        let int = |value: &Value| match value {
            Value::Int(n) => *n,
            _ => unreachable!("граница всегда `Int`"),
        };
        Value::Range(Rc::new(Self {
            start: start.map(int),
            end: end.map(int),
            exclusive,
        }))
    }

    /// Первое и последнее число, если считать с `start` до `end`. `None`, если чисел нет.
    fn edges(&self, start: i64, end: i64) -> Option<(i64, i64)> {
        let last = if self.exclusive {
            end.checked_sub(1)?
        } else {
            end
        };
        (start <= last).then_some((start, last))
    }

    /// Начало. Диапазон без него сюда не попадает: обойти его нельзя.
    fn first(&self) -> i64 {
        self.start.expect("обход начинают только с начала")
    }

    /// Сколько раз выполнится обход. Столько, сколько не помещается в `Int`, пройти нельзя.
    pub fn passes(&self) -> i64 {
        let count = self.end.map(|end| count(self.edges(self.first(), end)));
        count.map_or(i64::MAX, |count| i64::try_from(count).unwrap_or(i64::MAX))
    }

    /// Число с этим номером в обходе. Без конца они могут кончиться.
    pub fn item(&self, index: i64) -> Outcome {
        let item = self.first().checked_add(index).map(Value::Int);
        item.ok_or_else(|| format!("переполнение `Int`: {} + 1", i64::MAX))
    }

    /// Номера элементов, которые попадают в срез массива такого размера.
    pub fn slice(&self, size: usize) -> Result<std::ops::Range<usize>, String> {
        if let Some(advice) = self.positive_form() {
            return Err(format!(
                "в срезе `{self}` отрицательная граница, а счёта с конца нет, размер массива \
                 {size}. Пиши `{advice}`"
            ));
        }
        let first = self.start.unwrap_or(0);
        let start = usize::try_from(first).ok();
        let Some(start) = start.filter(|start| *start <= size) else {
            return Err(format!(
                "срез `{self}` начинается за концом массива, размер массива {size}"
            ));
        };
        let edges = self.end.map(|end| self.edges(first, end));
        let end = match edges {
            None => size,
            Some(None) => start,
            Some(Some((_, last))) => {
                usize::try_from(last).map_or(size, |last| last.saturating_add(1).min(size))
            }
        };
        // Начало может стоять сразу за последним элементом, а конец дальше быть не может.
        Ok(start..end.max(start))
    }

    /// Как написать срез, если граница отрицательная.
    fn positive_form(&self) -> Option<String> {
        let place = |bound: i64| match bound {
            0.. => bound.to_string(),
            _ => format!("items.size - {}", bound.unsigned_abs()),
        };
        let negative = self.start.is_some_and(|start| start < 0);
        let start = self.start.map_or(String::new(), place);
        match self.end {
            Some(-1) if !self.exclusive => {
                let start = if start.is_empty() { "0" } else { &start };
                Some(format!("items[{start}..]"))
            }
            Some(end) if end < 0 || negative => {
                let dots = if self.exclusive { "..." } else { ".." };
                Some(format!("items[{start}{dots}{}]", place(end)))
            }
            None if negative => Some(format!("items[{start}..]")),
            _ => None,
        }
    }

    /// Метод без блока. Имя и число аргументов уже проверили.
    pub fn method(&self, name: &str, args: &[Value]) -> Outcome {
        if let [wanted] = args {
            return self.include(wanted);
        }
        let Some(start) = self.start else {
            return Err(format!("`{name}`: у диапазона `{self}` нет начала"));
        };
        let Some(end) = self.end else {
            return Err(format!("`{name}`: у диапазона `{self}` нет конца"));
        };
        let edges = self.edges(start, end);
        let count = count(edges);
        let int = |value: i128| {
            let value = i64::try_from(value).map(Value::Int);
            value.map_err(|_| format!("`{name}`: результат для `{self}` не помещается в `Int`"))
        };
        match name {
            "size" => int(count),
            // Самое большое произведение здесь около 2^126.
            "sum" => int(edges.map_or(0, |(first, last)| {
                count * (i128::from(first) + i128::from(last)) / 2
            })),
            "to_a" => {
                let mut items = Vec::new();
                let size = usize::try_from(count).ok();
                let reserved = size.and_then(|size| items.try_reserve_exact(size).ok());
                if reserved.is_none() {
                    return Err(format!("`to_a`: на числа из `{self}` не хватает памяти"));
                }
                if let Some((first, last)) = edges {
                    items.extend((first..=last).map(Value::Int));
                }
                Ok(Value::array(items))
            }
            _ => unreachable!("имя есть в `methods`"),
        }
    }

    /// Лежит ли число между границами.
    pub fn include(&self, wanted: &Value) -> Outcome {
        let compare = |bound: i64| match wanted {
            Value::Int(n) => bound.cmp(n),
            Value::Float(n) => int_with_float(bound, *n),
            _ => unreachable!("не число сюда не доходит"),
        };
        match wanted {
            Value::Int(_) | Value::Float(_) => {}
            Value::Nil => return Ok(Value::Bool(false)),
            _ => {
                let ty = wanted.type_name();
                return Err(format!("`include?`: в `Range` ищут число, а это `{ty}`"));
            }
        }
        let after_start = self.start.is_none_or(|start| compare(start).is_le());
        let before_end = match self.end.map(compare) {
            None | Some(Ordering::Greater) => true,
            Some(Ordering::Equal) => !self.exclusive,
            Some(Ordering::Less) => false,
        };
        Ok(Value::Bool(after_start && before_end))
    }
}

fn count(edges: Option<(i64, i64)>) -> i128 {
    edges.map_or(0, |(first, last)| i128::from(last) - i128::from(first) + 1)
}
