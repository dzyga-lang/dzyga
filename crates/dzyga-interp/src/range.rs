//! Диапазон целых чисел: `1..3`, `1...3` и `1..` без конца.

use std::cmp::Ordering;
use std::fmt;
use std::rc::Rc;

use crate::ops::{Outcome, int_with_float};
use crate::value::Value;

/// Равны диапазоны с одинаковой записью, а не с одинаковыми числами.
#[derive(Debug, PartialEq, Eq, Hash)]
pub struct Range {
    pub start: i64,
    /// `None` у `1..`
    pub end: Option<i64>,
    /// `1...3`
    pub exclusive: bool,
}

impl fmt::Display for Range {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let dots = if self.exclusive { "..." } else { ".." };
        write!(f, "{}{dots}", self.start)?;
        self.end.map_or(Ok(()), |end| write!(f, "{end}"))
    }
}

impl Range {
    /// Границы уже проверил `Bound`.
    pub fn value(start: &Value, end: Option<&Value>, exclusive: bool) -> Value {
        let int = |value: &Value| match value {
            Value::Int(n) => *n,
            _ => unreachable!("граница всегда `Int`"),
        };
        Value::Range(Rc::new(Self {
            start: int(start),
            end: end.map(int),
            exclusive,
        }))
    }

    /// Первое и последнее число. `None`, если чисел нет.
    fn edges(&self, end: i64) -> Option<(i64, i64)> {
        let last = if self.exclusive {
            end.checked_sub(1)?
        } else {
            end
        };
        (self.start <= last).then_some((self.start, last))
    }

    /// Сколько раз выполнится обход. Столько, сколько не помещается в `Int`, пройти нельзя.
    pub fn passes(&self) -> i64 {
        let count = self.end.map(|end| count(self.edges(end)));
        count.map_or(i64::MAX, |count| i64::try_from(count).unwrap_or(i64::MAX))
    }

    /// Число с этим номером в обходе. Без конца они могут кончиться.
    pub fn item(&self, index: i64) -> Outcome {
        let item = self.start.checked_add(index).map(Value::Int);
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
        let start = usize::try_from(self.start).ok();
        let Some(start) = start.filter(|start| *start <= size) else {
            return Err(format!(
                "срез `{self}` начинается за концом массива, размер массива {size}"
            ));
        };
        let edges = self.end.map(|end| self.edges(end));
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
        let start = place(self.start);
        match self.end {
            Some(-1) if !self.exclusive => Some(format!("items[{start}..]")),
            Some(end) if end < 0 || self.start < 0 => {
                let dots = if self.exclusive { "..." } else { ".." };
                Some(format!("items[{start}{dots}{}]", place(end)))
            }
            None if self.start < 0 => Some(format!("items[{start}..]")),
            _ => None,
        }
    }

    /// Метод без блока. Имя и число аргументов уже проверили.
    pub fn method(&self, name: &str, args: &[Value]) -> Outcome {
        if let [wanted] = args {
            return self.include(wanted);
        }
        let Some(end) = self.end else {
            return Err(format!("`{name}`: у диапазона `{self}` нет конца"));
        };
        let edges = self.edges(end);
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
            Value::Int(n) => Some(bound.cmp(n)),
            Value::Float(n) => Some(int_with_float(bound, *n)),
            _ => None,
        };
        let Some(start) = compare(self.start) else {
            if matches!(wanted, Value::Nil) {
                return Ok(Value::Bool(false));
            }
            let ty = wanted.type_name();
            return Err(format!("`include?`: в `Range` ищут число, а это `{ty}`"));
        };
        let before_end = match self.end.and_then(compare) {
            None | Some(Ordering::Greater) => true,
            Some(Ordering::Equal) => !self.exclusive,
            Some(Ordering::Less) => false,
        };
        Ok(Value::Bool(start.is_le() && before_end))
    }
}

fn count(edges: Option<(i64, i64)>) -> i128 {
    edges.map_or(0, |(first, last)| i128::from(last) - i128::from(first) + 1)
}
