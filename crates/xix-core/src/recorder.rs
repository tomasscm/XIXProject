//! Daily time series of aggregate indicators.

use crate::calendar::Date;

/// One day's named values, filled in by the model. The buffer is reused
/// from day to day, so recording allocates nothing in the steady state.
#[derive(Debug, Clone, Default)]
pub struct Observation {
    names: Vec<&'static str>,
    values: Vec<f64>,
}

impl Observation {
    pub fn push(&mut self, name: &'static str, value: f64) {
        self.names.push(name);
        self.values.push(value);
    }

    pub fn clear(&mut self) {
        self.names.clear();
        self.values.clear();
    }

    pub fn names(&self) -> &[&'static str] {
        &self.names
    }

    pub fn values(&self) -> &[f64] {
        &self.values
    }
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum RecorderError {
    #[error("observation columns changed on {date}: expected {expected:?}, got {got:?}")]
    ColumnsChanged {
        date: Date,
        expected: Vec<&'static str>,
        got: Vec<&'static str>,
    },
}

/// A table with one row per day. The first observation fixes the columns;
/// later ones must use the same names in the same order. Values are stored
/// row by row in one flat `Vec`, so appending is cheap and a row is a slice.
#[derive(Debug, Clone, Default)]
pub struct Recorder {
    names: Vec<&'static str>,
    dates: Vec<Date>,
    values: Vec<f64>,
}

impl Recorder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, date: Date, obs: &Observation) -> Result<(), RecorderError> {
        if self.dates.is_empty() && self.names.is_empty() {
            self.names = obs.names.clone();
        } else if self.names != obs.names {
            return Err(RecorderError::ColumnsChanged {
                date,
                expected: self.names.clone(),
                got: obs.names.clone(),
            });
        }
        self.dates.push(date);
        self.values.extend_from_slice(&obs.values);
        Ok(())
    }

    pub fn names(&self) -> &[&'static str] {
        &self.names
    }

    /// Number of rows (days recorded).
    pub fn len(&self) -> usize {
        self.dates.len()
    }

    pub fn is_empty(&self) -> bool {
        self.dates.is_empty()
    }

    pub fn date(&self, row: usize) -> Date {
        self.dates[row]
    }

    pub fn row(&self, row: usize) -> &[f64] {
        let n = self.names.len();
        &self.values[row * n..(row + 1) * n]
    }

    pub fn column_index(&self, name: &str) -> Option<usize> {
        self.names.iter().position(|&n| n == name)
    }

    /// The latest value of a column.
    pub fn last(&self, name: &str) -> Option<f64> {
        let col = self.column_index(name)?;
        let last = self.len().checked_sub(1)?;
        Some(self.row(last)[col])
    }

    /// All values of one column, oldest first.
    pub fn column(&self, name: &str) -> Option<impl Iterator<Item = f64> + '_> {
        let col = self.column_index(name)?;
        let n = self.names.len();
        Some(self.values.iter().skip(col).step_by(n).copied())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_and_columns() {
        let d = Date::parse("1850-06-01").unwrap();
        let mut rec = Recorder::new();
        let mut obs = Observation::default();
        for i in 0..3 {
            obs.clear();
            obs.push("a", f64::from(i));
            obs.push("b", f64::from(i) * 10.0);
            rec.push(d.add_days(i as u32), &obs).unwrap();
        }
        assert_eq!(rec.len(), 3);
        assert_eq!(rec.row(1), &[1.0, 10.0]);
        assert_eq!(rec.last("b"), Some(20.0));
        assert_eq!(
            rec.column("a").unwrap().collect::<Vec<_>>(),
            vec![0.0, 1.0, 2.0]
        );
        obs.clear();
        obs.push("a", 0.0);
        assert!(rec.push(d, &obs).is_err());
    }
}
