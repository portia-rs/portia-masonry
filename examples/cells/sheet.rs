//! The graph: a Portia cell for each cell of the sheet, joined to the ones
//! its formula reads. An edit rewires them, and Portia works out what else
//! has to change.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use portia::*;

use crate::formula::{CellId, Content, Error, Expr, Number, Op, Value};

#[derive(Clone, Copy, Debug, Trace)]
pub struct Size {
    pub columns: usize,
    pub rows: usize,
}

impl Size {
    /// Where a cell comes, going along each row in turn, if it's in the
    /// sheet.
    pub fn index(self, id: CellId) -> Option<usize> {
        (id.column < self.columns && id.row < self.rows)
            .then_some(id.row * self.columns + id.column)
    }

    pub fn ids(self) -> impl Iterator<Item = CellId> {
        let row = move |row| (0..self.columns).map(move |column| CellId { column, row });
        (0..self.rows).flat_map(row)
    }

    /// Every cell in the rectangle with these corners, if they're both in
    /// the sheet.
    fn rectangle(self, a: CellId, b: CellId) -> Option<Vec<usize>> {
        self.index(a).and(self.index(b))?;
        let columns = a.column.min(b.column)..=a.column.max(b.column);
        let mut cells = Vec::new();
        for row in a.row.min(b.row)..=a.row.max(b.row) {
            for column in columns.clone() {
                cells.extend(self.index(CellId { column, row }));
            }
        }
        Some(cells)
    }
}

#[derive(Clone, Copy, Trace)]
pub struct Inputs {
    /// A cell, and the whole text someone has typed in it. A cell outside
    /// the sheet is ignored.
    pub edit: Input<(CellId, String)>,
}

#[derive(Clone, Trace)]
pub struct Outputs {
    /// In the order [`Size::index`] gives.
    pub cells: Vec<SheetCell>,
}

#[derive(Clone, Copy, Trace)]
pub struct SheetCell {
    /// What was typed.
    pub text: Cell<String>,
    /// What it shows.
    pub value: Cell<Value>,
}

pub fn sheet(b: &mut Portable, size: Size) -> (Inputs, Outputs) {
    let (edit, edit_in) = b.input::<(CellId, String)>();
    let (formulas, formulas_loop) = b.state_loop::<Formulas>();
    let edits = edit
        .snapshot(formulas, |(id, text), formulas: &Formulas| {
            formulas.plan(id, text).map(Arc::new)
        })
        .filter_map(|edit| edit)
        .share(b);
    let next = edits.accumulate_mut(b, Formulas::new(size), |edit, formulas: &mut Formulas| {
        formulas.apply(&edit);
    });
    formulas_loop.close(b, next);

    // Cells are rejoined after the edit that lets them be. Until it's done,
    // the edited cell still counts as reading what it used to, and with the
    // cells rejoined that can make the very loop it's getting rid of.
    let rejoined = edits
        .filter(|edit| !edit.rejoined.is_empty())
        .map(|edit| Arc::new(edit.rejoined.clone()))
        .defer(b);
    let rewire = edits
        .map(|edit| Arc::new(BTreeMap::from([(edit.index, edit.wiring.clone())])))
        .or_else(b, rejoined)
        .share(b);

    // Any cell may read any other, so they're all declared before any is
    // defined.
    let count = size.columns * size.rows;
    let (values, loops): (Vec<_>, Vec<_>) = (0..count).map(|_| b.cell_loop::<Value>()).unzip();
    let grid = Grid {
        size,
        values: values.clone().into(),
    };
    let empty = b.constant(Value::Empty);
    let mut cells = Vec::with_capacity(count);
    for (index, value_loop) in loops.into_iter().enumerate() {
        let text = edits
            .filter_map(move |edit| (edit.index == index).then(|| edit.text.clone()))
            .hold(b, String::new());
        // `grid` needs no `depends`, since every value is an output and so
        // lives as long as the graph.
        let grid = grid.clone();
        let wired = rewire
            .filter_map(move |rewire| rewire.get(&index).cloned())
            .construct(b, move |b, wiring| grid.wire(b, &wiring))
            .hold(b, empty)
            .switch_cell(b);
        // `calm` stores the value, where a formula's own cells only work it
        // out when they're read, so reading a cell needn't go back through
        // all the formulas before it. It also stops an update at a cell whose
        // value comes out the same.
        let calm = wired.calm(b);
        value_loop.close(b, calm);
        let value = values[index];
        cells.push(SheetCell { text, value });
    }
    (Inputs { edit: edit_in }, Outputs { cells })
}

// --- Finding loops, before Portia would.

/// The sheet's formulas as plain data, to find the loops in.
///
/// Portia refuses to be wired in a loop by poisoning the graph, so a cell
/// that would close one is cut off: it reads nothing, and shows the error.
/// The rest of the loop shows it too, from reading that cell.
#[derive(Trace)]
struct Formulas {
    size: Size,
    contents: Vec<Content>,
    /// The cells each one's formula reads, cut off or not.
    reads: Vec<Vec<usize>>,
    /// Every loop has at least one of these in it, and each is in a loop.
    cut: BTreeSet<usize>,
}

/// An edit, and everything that follows from it.
struct Edit {
    index: usize,
    text: String,
    content: Content,
    reads: Vec<usize>,
    cut: BTreeSet<usize>,
    /// How to wire the cell that was edited.
    wiring: Wiring,
    /// How to wire the others that were cut off and needn't be now.
    rejoined: BTreeMap<usize, Wiring>,
}

#[derive(Clone)]
enum Wiring {
    Cut,
    Content(Content),
}

impl Formulas {
    fn new(size: Size) -> Self {
        let count = size.columns * size.rows;
        Formulas {
            size,
            contents: vec![Content::Plain(Value::Empty); count],
            reads: vec![Vec::new(); count],
            cut: BTreeSet::new(),
        }
    }

    fn plan(&self, id: CellId, text: String) -> Option<Edit> {
        let index = self.size.index(id)?;
        let content = Content::parse(&text);
        let mut reads = Vec::new();
        if let Content::Formula(expr) = &content {
            cells_read(expr, self.size, &mut reads);
        }

        // The cells that aren't cut have no loop among them. Join the edited
        // cell on, unless that would make one, then each of the others.
        let mut cut = self.cut.clone();
        cut.insert(index);
        let mut join = |cell: usize, content: &Content| {
            cut.remove(&cell);
            let closes_loop = reaches_itself(cell, self.reads.len(), |read| match read {
                _ if cut.contains(&read) => &[],
                _ if read == index => &reads,
                _ => &self.reads[read],
            });
            if closes_loop {
                cut.insert(cell);
                return Wiring::Cut;
            }
            Wiring::Content(content.clone())
        };
        let wiring = join(index, &content);
        let mut rejoined = BTreeMap::new();
        for &cell in self.cut.iter().filter(|&&cell| cell != index) {
            let wiring = join(cell, &self.contents[cell]);
            if !matches!(wiring, Wiring::Cut) {
                rejoined.insert(cell, wiring);
            }
        }
        Some(Edit {
            index,
            text,
            content,
            reads,
            cut,
            wiring,
            rejoined,
        })
    }

    fn apply(&mut self, edit: &Edit) {
        self.contents[edit.index] = edit.content.clone();
        self.reads[edit.index] = edit.reads.clone();
        self.cut = edit.cut.clone();
    }
}

fn cells_read(expr: &Expr, size: Size, reads: &mut Vec<usize>) {
    match expr {
        Expr::Number(_) => {}
        Expr::Cell(id) => reads.extend(size.index(*id)),
        Expr::Sum(from, to) => reads.extend(size.rectangle(*from, *to).into_iter().flatten()),
        Expr::Negate(expr) => cells_read(expr, size, reads),
        Expr::Binary(left, _, right) => {
            cells_read(left, size, reads);
            cells_read(right, size, reads);
        }
    }
}

/// Whether following what each cell reads leads from `cell` back to it.
fn reaches_itself<'a>(cell: usize, count: usize, reads: impl Fn(usize) -> &'a [usize]) -> bool {
    let mut seen = vec![false; count];
    let mut waiting = vec![cell];
    while let Some(next) = waiting.pop() {
        for &read in reads(next) {
            if read == cell {
                return true;
            }
            if !seen[read] {
                seen[read] = true;
                waiting.push(read);
            }
        }
    }
    false
}

// --- Wiring a cell to the ones it reads.

#[derive(Clone)]
struct Grid {
    size: Size,
    values: Arc<[Cell<Value>]>,
}

impl Grid {
    fn wire(&self, b: &mut Portable, wiring: &Wiring) -> Cell<Value> {
        match wiring {
            Wiring::Cut => b.constant(Value::Error(Error::Loop)),
            Wiring::Content(Content::Plain(value)) => b.constant(value.clone()),
            // On its own a cell's name can stand for text too.
            Wiring::Content(Content::Formula(Expr::Cell(id))) => match self.size.index(*id) {
                Some(index) => self.values[index],
                None => b.constant(Value::Error(Error::NoSuchCell)),
            },
            Wiring::Content(Content::Formula(expr)) => {
                self.number(b, expr).map_cell(b, |number| (*number).into())
            }
        }
    }

    fn number(&self, b: &mut Portable, expr: &Expr) -> Cell<Number> {
        match expr {
            Expr::Number(number) => b.constant(Ok(*number)),
            Expr::Cell(id) => match self.size.index(*id) {
                Some(index) => self.values[index].map_cell(b, Value::operand),
                None => b.constant(Err(Error::NoSuchCell)),
            },
            Expr::Sum(from, to) => match self.size.rectangle(*from, *to) {
                Some(cells) => self.sum(b, &cells),
                None => b.constant(Err(Error::NoSuchCell)),
            },
            Expr::Negate(expr) => {
                let number = self.number(b, expr);
                number.map_cell(b, |number| number.map(|number| -number))
            }
            Expr::Binary(left, op, right) => {
                let (left, right) = (self.number(b, left), self.number(b, right));
                let op = *op;
                (left, right).lift(b, move |left, right| op.apply(*left, *right))
            }
        }
    }

    /// Adds in pairs, then pairs of pairs, so a change to one cell goes
    /// through only a few additions.
    fn sum(&self, b: &mut Portable, cells: &[usize]) -> Cell<Number> {
        match cells {
            [] => b.constant(Ok(0.0)),
            [cell] => self.values[*cell].map_cell(b, Value::summand),
            _ => {
                let (left, right) = cells.split_at(cells.len() / 2);
                let (left, right) = (self.sum(b, left), self.sum(b, right));
                (left, right).lift(b, |left, right| Op::Add.apply(*left, *right))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;

    struct Sheet {
        runtime: Runtime,
        size: Size,
        inputs: Inputs,
        outputs: Outputs,
    }

    impl Sheet {
        fn new(columns: usize, rows: usize) -> Self {
            let size = Size { columns, rows };
            let mut runtime = Runtime::local();
            runtime.set_collect_after_every_unit(columns * rows < 100);
            let (inputs, outputs) = runtime.build(|b| sheet(&mut b.portable(), size));
            Sheet {
                runtime,
                size,
                inputs,
                outputs,
            }
        }

        fn set(&mut self, name: &str, text: &str) {
            let id = CellId::parse(name).unwrap();
            self.runtime.send(self.inputs.edit, (id, text.to_owned()));
        }

        fn cell(&self, name: &str) -> SheetCell {
            let id = CellId::parse(name).unwrap();
            self.outputs.cells[self.size.index(id).unwrap()]
        }

        /// What the cell shows.
        fn get(&self, name: &str) -> String {
            self.runtime.sample(self.cell(name).value).to_string()
        }
    }

    #[test]
    fn formulas_follow_the_cells_they_read() {
        let mut sheet = Sheet::new(3, 4);
        sheet.set("A0", "2");
        sheet.set("B0", "=A0*10");
        sheet.set("C0", "=B0+A0");
        assert_eq!(
            (sheet.get("B0"), sheet.get("C0")),
            ("20".into(), "22".into())
        );
        sheet.set("A0", "3");
        assert_eq!(
            (sheet.get("B0"), sheet.get("C0")),
            ("30".into(), "33".into())
        );
        sheet.set("B0", "1");
        assert_eq!(sheet.get("C0"), "4");
        assert_eq!(sheet.runtime.sample(sheet.cell("C0").text), "=B0+A0");
    }

    #[test]
    fn a_sum_skips_text_and_arithmetic_refuses_it() {
        let mut sheet = Sheet::new(3, 4);
        sheet.set("A0", "Total");
        sheet.set("A1", "1");
        sheet.set("B3", "2.5");
        sheet.set("C0", "=SUM(B3:A0)");
        sheet.set("C1", "=A0+1");
        sheet.set("C2", "=A0");
        sheet.set("C3", "=A2-1");
        assert_eq!(sheet.get("C0"), "3.5");
        assert_eq!(sheet.get("C1"), "#NUMBER?");
        assert_eq!(sheet.get("C2"), "Total");
        assert_eq!(sheet.get("C3"), "-1");
    }

    #[test]
    fn cells_outside_the_sheet_are_an_error_to_read_and_ignored_to_edit() {
        let mut sheet = Sheet::new(3, 4);
        sheet.set("D0", "1");
        sheet.set("A0", "=D0");
        sheet.set("A1", "=1+A4");
        sheet.set("A2", "=SUM(A0:Z999999999)");
        for name in ["A0", "A1", "A2"] {
            assert_eq!(sheet.get(name), "#CELL?");
        }
    }

    #[test]
    fn a_loop_is_an_error_until_any_cell_in_it_changes() {
        for fixed in ["A0", "A1", "A2"] {
            let mut sheet = Sheet::new(3, 4);
            sheet.set("A0", "=A1+1");
            sheet.set("A1", "=A2+1");
            sheet.set("B0", "=A0*2");
            sheet.set("A2", "=A0+1");
            for name in ["A0", "A1", "A2", "B0"] {
                assert_eq!(sheet.get(name), "#LOOP");
            }
            sheet.set("C3", "=1+1");
            assert_eq!(sheet.get("C3"), "2");

            sheet.set(fixed, "10");
            let expected = match fixed {
                "A0" => ["10", "12", "11", "20"],
                "A1" => ["11", "10", "12", "22"],
                _ => ["12", "11", "10", "24"],
            };
            let shown = ["A0", "A1", "A2", "B0"].map(|name| sheet.get(name));
            assert_eq!(shown, expected, "after fixing {fixed}");
        }
    }

    #[test]
    fn a_cell_can_loop_through_itself_or_a_sum() {
        let mut sheet = Sheet::new(3, 4);
        sheet.set("A0", "=A0");
        sheet.set("B3", "=SUM(B0:B3)");
        assert_eq!(
            (sheet.get("A0"), sheet.get("B3")),
            ("#LOOP".into(), "#LOOP".into())
        );
        sheet.set("B3", "=SUM(B0:B2)");
        assert_eq!(sheet.get("B3"), "0");
    }

    #[test]
    fn a_cell_that_reads_another_twice_over_changes_once() {
        let mut sheet = Sheet::new(3, 4);
        sheet.set("B0", "=A0+1");
        sheet.set("B1", "=A0+2");
        sheet.set("C0", "=B0+B1");
        let shown = Rc::new(RefCell::new(Vec::new()));
        let log = shown.clone();
        let value = sheet.cell("C0").value;
        let _listener = sheet.runtime.listen_steps(value, move |value: &Value| {
            log.borrow_mut().push(value.to_string());
        });
        sheet.set("A0", "10");
        assert_eq!(*shown.borrow(), ["23"]);
    }

    /// Portia recurses along a chain as it wires up its end, so this needs
    /// more stack than a test gets. It has what a main thread does on Linux.
    #[test]
    fn a_chain_can_be_as_long_as_the_sheet() {
        let test = || {
            let mut sheet = Sheet::new(26, 100);
            let names: Vec<String> = sheet.size.ids().map(|id| id.to_string()).collect();
            for pair in names.windows(2) {
                sheet.set(&pair[1], &format!("={}+1", pair[0]));
            }
            sheet.set("A0", "1");
            assert_eq!(sheet.get("Z99"), "2600");
            sheet.set("A0", "=Z99");
            assert_eq!(sheet.get("A0"), "#LOOP");
            assert_eq!(sheet.get("Z99"), "#LOOP");
            sheet.set("A0", "2");
            assert_eq!(sheet.get("Z99"), "2601");
        };
        let thread = std::thread::Builder::new().stack_size(8 << 20);
        thread.spawn(test).unwrap().join().unwrap();
    }

    #[test]
    fn a_formula_can_be_as_long_as_it_is_allowed_to_be() {
        let mut sheet = Sheet::new(3, 4);
        sheet.set("A0", "2");
        sheet.set("B0", &format!("=A0{}", "+1".repeat(498)));
        assert_eq!(sheet.get("B0"), "500");
        sheet.set("B1", &format!("={}A0{}", "(".repeat(499), ")".repeat(499)));
        assert_eq!(sheet.get("B1"), "2");
        sheet.set("B2", &format!("={}A0", "-".repeat(998)));
        assert_eq!(sheet.get("B2"), "2");
    }

    // --- Random edits, against working everything out from scratch.

    /// Works out every cell the slow, obvious way.
    struct Oracle {
        size: Size,
        contents: Vec<Content>,
    }

    impl Oracle {
        fn reads(&self, cell: usize) -> Vec<usize> {
            let mut reads = Vec::new();
            if let Content::Formula(expr) = &self.contents[cell] {
                cells_read(expr, self.size, &mut reads);
            }
            reads
        }

        fn is_looped(&self, cell: usize) -> bool {
            let mut reached = self.reads(cell);
            let mut done = 0;
            while let Some(&next) = reached.get(done) {
                done += 1;
                for read in self.reads(next) {
                    if !reached.contains(&read) {
                        reached.push(read);
                    }
                }
            }
            reached.contains(&cell)
        }

        fn values(&self) -> Vec<Value> {
            let mut known = vec![None; self.contents.len()];
            for (cell, known) in known.iter_mut().enumerate() {
                if self.is_looped(cell) {
                    *known = Some(Value::Error(Error::Loop));
                }
            }
            (0..known.len())
                .map(|cell| self.value(cell, &mut known))
                .collect()
        }

        fn value(&self, cell: usize, known: &mut Vec<Option<Value>>) -> Value {
            if let Some(value) = &known[cell] {
                return value.clone();
            }
            let value = match &self.contents[cell] {
                Content::Plain(value) => value.clone(),
                Content::Formula(Expr::Cell(id)) => self.named(*id, known),
                Content::Formula(expr) => self.number(expr, known).into(),
            };
            known[cell] = Some(value.clone());
            value
        }

        fn named(&self, id: CellId, known: &mut Vec<Option<Value>>) -> Value {
            match self.size.index(id) {
                Some(cell) => self.value(cell, known),
                None => Value::Error(Error::NoSuchCell),
            }
        }

        fn number(&self, expr: &Expr, known: &mut Vec<Option<Value>>) -> Number {
            match expr {
                Expr::Number(number) => Ok(*number),
                Expr::Cell(id) => self.named(*id, known).operand(),
                Expr::Sum(from, to) => {
                    let cells = self.size.rectangle(*from, *to).ok_or(Error::NoSuchCell)?;
                    let mut sum = Ok(0.0);
                    for cell in cells {
                        sum = Op::Add.apply(sum, self.value(cell, known).summand());
                    }
                    sum
                }
                Expr::Negate(expr) => Ok(-self.number(expr, known)?),
                Expr::Binary(left, op, right) => {
                    let left = self.number(left, known);
                    op.apply(left, self.number(right, known))
                }
            }
        }
    }

    /// A small xorshift generator, so a failure can be run again.
    struct Random(u64);

    impl Random {
        fn below(&mut self, limit: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 16) as usize % limit
        }

        /// A cell, sometimes just outside the sheet.
        fn cell(&mut self, size: Size) -> CellId {
            let outside = usize::from(self.below(40) == 0);
            CellId {
                column: self.below(size.columns + outside),
                row: self.below(size.rows + outside),
            }
        }

        fn text(&mut self, size: Size) -> String {
            let (a, b, n) = (self.cell(size), self.cell(size), self.below(10));
            match self.below(12) {
                0 => String::new(),
                1 => "text".to_owned(),
                2 => "=1+".to_owned(),
                3 | 4 => n.to_string(),
                5 => format!("={a}"),
                6 => format!("=SUM({a}:{b})"),
                7 => format!("={a}/{b}"),
                8 => format!("=-({a}-{n})"),
                9 => format!("={a}*{n}"),
                _ => format!("={a}+{b}"),
            }
        }
    }

    /// Whether they're the same, but for adding up in a different order.
    fn agree(a: &Value, b: &Value) -> bool {
        match (a, b) {
            (Value::Number(a), Value::Number(b)) => {
                (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
            }
            _ => a == b,
        }
    }

    #[test]
    fn random_edits_give_what_working_it_out_from_scratch_does() {
        let (mut in_loops, mut let_out) = (0, 0);
        for seed in 1..=150 {
            let mut random = Random(0x9E37_79B9_7F4A_7C15_u64.wrapping_mul(seed));
            let mut sheet = Sheet::new(3, 4);
            let size = sheet.size;
            let mut oracle = Oracle {
                size,
                contents: vec![Content::Plain(Value::Empty); 12],
            };
            let mut history = Vec::new();
            let mut were_looped = 0;
            for _ in 0..60 {
                let (id, text) = (random.cell(size), random.text(size));
                history.push(format!("{id} {text}"));
                if let Some(cell) = size.index(id) {
                    oracle.contents[cell] = Content::parse(&text);
                }
                sheet.runtime.send(sheet.inputs.edit, (id, text));

                let expected = oracle.values();
                for (cell, expected) in expected.iter().enumerate() {
                    let shown = sheet.runtime.sample(sheet.outputs.cells[cell].value);
                    assert!(
                        agree(shown, expected),
                        "seed {seed}: cell {cell} is {shown:?}, not {expected:?}, after {history:#?}"
                    );
                }
                let looped = (0..12).filter(|&cell| oracle.is_looped(cell)).count();
                in_loops += usize::from(looped > 1);
                let_out += usize::from(looped < were_looped);
                were_looped = looped;
            }
        }
        // The test means little unless loops come and go in it.
        assert!(in_loops > 500 && let_out > 500, "{in_loops}, {let_out}");
    }
}
