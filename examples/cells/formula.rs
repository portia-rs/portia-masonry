//! What can be typed in a cell: nothing, a number, some text, or a formula
//! such as `=A1 + 2 * SUM(B0:B9)`.

use std::fmt;

use portia::Trace;

/// A cell's column, where A is 0, and its row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Trace)]
pub struct CellId {
    pub column: usize,
    pub row: usize,
}

impl CellId {
    /// Reads a name such as `A1`, in either case.
    #[cfg(test)]
    pub fn parse(name: &str) -> Option<CellId> {
        let mut parser = Parser { rest: name };
        let id = parser.cell().ok()?;
        parser.rest.is_empty().then_some(id)
    }
}

impl fmt::Display for CellId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let column = char::from(b'A' + self.column as u8);
        write!(f, "{column}{}", self.row)
    }
}

/// What a cell shows.
#[derive(Clone, Debug, PartialEq, Trace)]
pub enum Value {
    Empty,
    Number(f64),
    Text(String),
    Error(Error),
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Empty => Ok(()),
            Value::Number(number) => write!(f, "{number}"),
            Value::Text(text) => f.write_str(text),
            Value::Error(error) => write!(f, "{error}"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Trace)]
pub enum Error {
    /// It isn't a formula we can read.
    Syntax,
    /// It names a cell that isn't in the sheet.
    NoSuchCell,
    /// It needs its own value, or that of a cell that does.
    Loop,
    /// It does arithmetic on text.
    NotANumber,
    DividesByZero,
    TooBig,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Error::Syntax => "#SYNTAX",
            Error::NoSuchCell => "#CELL?",
            Error::Loop => "#LOOP",
            Error::NotANumber => "#NUMBER?",
            Error::DividesByZero => "#DIV/0",
            Error::TooBig => "#TOOBIG",
        })
    }
}

/// The result of arithmetic. An error on the left wins, except that a loop
/// always does, so that every cell in one shows it.
pub type Number = Result<f64, Error>;

impl From<Number> for Value {
    fn from(number: Number) -> Value {
        number.map_or_else(Value::Error, Value::Number)
    }
}

impl Value {
    /// The value in arithmetic, where an empty cell is 0.
    pub fn operand(&self) -> Number {
        match self {
            Value::Empty => Ok(0.0),
            Value::Number(number) => Ok(*number),
            Value::Text(_) => Err(Error::NotANumber),
            Value::Error(error) => Err(*error),
        }
    }

    /// The value in a `SUM`, which skips text.
    pub fn summand(&self) -> Number {
        match self {
            Value::Text(_) => Ok(0.0),
            _ => self.operand(),
        }
    }
}

/// What someone has typed in a cell.
#[derive(Clone, Debug, PartialEq, Trace)]
pub enum Content {
    /// Anything but a formula, which shows as itself.
    Plain(Value),
    Formula(Expr),
}

#[derive(Clone, Debug, PartialEq, Trace)]
pub enum Expr {
    Number(f64),
    Cell(CellId),
    /// Every cell in the rectangle with these corners.
    Sum(CellId, CellId),
    Negate(Box<Expr>),
    Binary(Box<Expr>, Op, Box<Expr>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Trace)]
pub enum Op {
    Add,
    Subtract,
    Multiply,
    Divide,
}

impl Op {
    pub fn apply(self, left: Number, right: Number) -> Number {
        if left == Err(Error::Loop) || right == Err(Error::Loop) {
            return Err(Error::Loop);
        }
        let (left, right) = (left?, right?);
        let result = match self {
            Op::Add => left + right,
            Op::Subtract => left - right,
            Op::Multiply => left * right,
            Op::Divide if right == 0.0 => return Err(Error::DividesByZero),
            Op::Divide => left / right,
        };
        if result.is_finite() {
            Ok(result)
        } else {
            Err(Error::TooBig)
        }
    }
}

/// Longer formulas are refused, since reading one nests as deep as its
/// brackets do.
const LONGEST: usize = 1000;

impl Content {
    pub fn parse(text: &str) -> Content {
        let trimmed = text.trim();
        if let Some(formula) = trimmed.strip_prefix('=') {
            return match parse_formula(formula) {
                Ok(expr) => Content::Formula(expr),
                Err(error) => Content::Plain(Value::Error(error)),
            };
        }
        Content::Plain(match trimmed.parse::<f64>() {
            _ if trimmed.is_empty() => Value::Empty,
            // Rust reads "inf" and "NaN" as numbers too.
            Ok(number) if number.is_finite() => Value::Number(number),
            _ => Value::Text(text.to_owned()),
        })
    }
}

fn parse_formula(text: &str) -> Result<Expr, Error> {
    if text.len() > LONGEST {
        return Err(Error::Syntax);
    }
    let mut parser = Parser { rest: text };
    let expr = parser.sum()?;
    parser.skip_spaces();
    if parser.rest.is_empty() {
        Ok(expr)
    } else {
        Err(Error::Syntax)
    }
}

struct Parser<'a> {
    rest: &'a str,
}

impl<'a> Parser<'a> {
    fn skip_spaces(&mut self) {
        self.rest = self.rest.trim_start();
    }

    /// Takes `symbol` if it's next, after any spaces.
    fn take(&mut self, symbol: char) -> bool {
        self.skip_spaces();
        let rest = self.rest.strip_prefix(symbol);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    fn expect(&mut self, symbol: char) -> Result<(), Error> {
        self.take(symbol).then_some(()).ok_or(Error::Syntax)
    }

    /// Takes characters for as long as they're `wanted`.
    fn take_while(&mut self, wanted: impl Fn(char) -> bool) -> &'a str {
        let end = self.rest.find(|c| !wanted(c)).unwrap_or(self.rest.len());
        let (taken, rest) = self.rest.split_at(end);
        self.rest = rest;
        taken
    }

    fn sum(&mut self) -> Result<Expr, Error> {
        let mut left = self.product()?;
        loop {
            let op = if self.take('+') {
                Op::Add
            } else if self.take('-') {
                Op::Subtract
            } else {
                return Ok(left);
            };
            left = Expr::Binary(Box::new(left), op, Box::new(self.product()?));
        }
    }

    fn product(&mut self) -> Result<Expr, Error> {
        let mut left = self.factor()?;
        loop {
            let op = if self.take('*') {
                Op::Multiply
            } else if self.take('/') {
                Op::Divide
            } else {
                return Ok(left);
            };
            left = Expr::Binary(Box::new(left), op, Box::new(self.factor()?));
        }
    }

    fn factor(&mut self) -> Result<Expr, Error> {
        if self.take('-') {
            return Ok(Expr::Negate(Box::new(self.factor()?)));
        }
        if self.take('(') {
            let expr = self.sum()?;
            self.expect(')')?;
            return Ok(expr);
        }
        self.skip_spaces();
        if self.rest.starts_with(|c: char| c.is_ascii_alphabetic()) {
            return self.cell_or_sum();
        }
        let digits = self.take_while(|c| c.is_ascii_digit() || c == '.');
        match digits.parse::<f64>() {
            Ok(number) if number.is_finite() => Ok(Expr::Number(number)),
            Ok(_) => Err(Error::TooBig),
            Err(_) => Err(Error::Syntax),
        }
    }

    fn cell_or_sum(&mut self) -> Result<Expr, Error> {
        let named = |name: &str| name.eq_ignore_ascii_case("SUM");
        if !self.rest.get(..3).is_some_and(named) {
            return self.cell().map(Expr::Cell);
        }
        self.rest = &self.rest[3..];
        self.expect('(')?;
        let from = self.cell()?;
        self.expect(':')?;
        let to = self.cell()?;
        self.expect(')')?;
        Ok(Expr::Sum(from, to))
    }

    /// A column letter, then a row, with no space between.
    fn cell(&mut self) -> Result<CellId, Error> {
        self.skip_spaces();
        let letter = self.take_while(|c| c.is_ascii_alphabetic());
        let row = self.take_while(|c| c.is_ascii_digit());
        match (letter.as_bytes(), row.parse()) {
            ([letter], Ok(row)) => Ok(CellId {
                column: usize::from(letter.to_ascii_uppercase() - b'A'),
                row,
            }),
            _ => Err(Error::Syntax),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The formula with every bracket written out.
    fn written(expr: &Expr) -> String {
        match expr {
            Expr::Number(number) => number.to_string(),
            Expr::Cell(id) => id.to_string(),
            Expr::Sum(from, to) => format!("SUM({from}:{to})"),
            Expr::Negate(expr) => format!("-{}", written(expr)),
            Expr::Binary(left, op, right) => {
                let op = match op {
                    Op::Add => '+',
                    Op::Subtract => '-',
                    Op::Multiply => '*',
                    Op::Divide => '/',
                };
                format!("({}{op}{})", written(left), written(right))
            }
        }
    }

    #[test]
    fn formulas_group_as_arithmetic_does() {
        for (text, expected) in [
            ("=1+2*3", "(1+(2*3))"),
            ("=1-2-3", "((1-2)-3)"),
            ("=8/4/2", "((8/4)/2)"),
            ("=(1+2)*3", "((1+2)*3)"),
            ("=-a1*-2.5", "(-A1*-2.5)"),
            (" = Z99 + sum( b0 : c9 ) ", "(Z99+SUM(B0:C9))"),
        ] {
            let Content::Formula(expr) = Content::parse(text) else {
                panic!("{text} isn't a formula");
            };
            assert_eq!(written(&expr), expected, "{text}");
        }
    }

    #[test]
    fn what_is_not_a_formula_is_a_syntax_error() {
        let long = format!("={}", "(".repeat(5000));
        let nested = format!("={}", "(".repeat(LONGEST));
        for text in [
            "=",
            "=1+",
            "=1 2",
            "=(1",
            "=1)",
            "=A",
            "=AB1",
            "=A 1",
            "=A1:A2",
            "=SUM(A1)",
            "=SUM",
            "=SUMA1",
            "=1.2.3",
            "=é",
            "=sué(A1:A2)",
            &long,
            &nested,
        ] {
            let error = Content::Plain(Value::Error(Error::Syntax));
            assert_eq!(Content::parse(text), error, "{text}");
        }
    }

    #[test]
    fn anything_else_is_a_number_or_text() {
        for (text, value) in [
            ("", Value::Empty),
            ("  ", Value::Empty),
            (" -2.50 ", Value::Number(-2.5)),
            ("inf", Value::Text("inf".to_owned())),
            ("NaN", Value::Text("NaN".to_owned())),
            ("A1", Value::Text("A1".to_owned())),
        ] {
            assert_eq!(Content::parse(text), Content::Plain(value), "{text}");
        }
    }

    #[test]
    fn arithmetic_that_has_no_answer_is_an_error() {
        assert_eq!(
            Op::Divide.apply(Ok(1.0), Ok(0.0)),
            Err(Error::DividesByZero)
        );
        assert_eq!(
            Op::Multiply.apply(Ok(f64::MAX), Ok(2.0)),
            Err(Error::TooBig)
        );
        let (text, zero) = (Err(Error::NotANumber), Err(Error::DividesByZero));
        assert_eq!(Op::Add.apply(text, zero), text);
        assert_eq!(Op::Add.apply(text, Err(Error::Loop)), Err(Error::Loop));
    }
}
