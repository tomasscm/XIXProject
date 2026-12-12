//! The stock-flow consistent ledger: who owns which financial claims on whom,
//! and every payment between sectors.
//!
//! # Model
//! A **position** is an amount of an instrument held by a *holder* and, for
//! inside money (deposits, loans, bonds, ...), owed by an *issuer*. The same
//! position is an asset of the holder and a liability of the issuer, so every
//! balance sheet balances by construction. Specie is *outside* money: an asset
//! with no issuer. Positions are never negative.
//!
//! All changes go through three doors:
//! - [`Ledger::pay`]: a payment for something (wages, purchases, taxes). It
//!   moves a claim and records an income/expenditure **flow**. The payer's net
//!   financial assets fall, the payee's rise.
//! - [`Ledger::exchange`]: a financial transaction (a loan, a bond purchase,
//!   a repayment). Two claims of equal value change hands. Nobody's net worth
//!   changes and no flow is recorded.
//! - [`Ledger::merge`] / [`Ledger::split`]: particle bookkeeping inside one
//!   sector.
//!
//! Paying with your own IOU creates it (a bank pays by crediting a deposit);
//! paying someone with a claim on themselves extinguishes it (repaying a
//! bank with that bank's deposits).
//!
//! # Invariants ([`Ledger::check`])
//! 1. Every flow row sums to zero across sectors (one sector's payment is
//!    another's receipt).
//! 2. For every sector, net financial assets recomputed from scratch equal
//!    the opening value plus net flows plus outside money received.
//! 3. The running per-sector totals match a full recount.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::ids::EntityId;
use crate::money::Money;

/// A government at some level: national, a state, a local government.
/// What the levels are is scenario data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct JurisdictionId(pub u16);

/// The columns of the flow matrix. Each government jurisdiction is its own
/// sector, so federal, state and local budgets can be told apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Sector {
    Households,
    Producers,
    Banks,
    Government(JurisdictionId),
    CentralBank,
    RestOfWorld,
}

impl fmt::Display for Sector {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Sector::Households => write!(f, "Households"),
            Sector::Producers => write!(f, "Producers"),
            Sector::Banks => write!(f, "Banks"),
            Sector::Government(j) => write!(f, "Government {}", j.0),
            Sector::CentralBank => write!(f, "Central bank"),
            Sector::RestOfWorld => write!(f, "Rest of world"),
        }
    }
}

/// Defines a fieldless enum together with `ALL`, `COUNT`, `index()` and
/// `label()`. A `macro_rules!` macro writes this repetitive code for us.
macro_rules! labelled_enum {
    ($(#[$meta:meta])* $name:ident { $($variant:ident => $label:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        pub enum $name { $($variant),+ }

        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant),+];
            pub const COUNT: usize = Self::ALL.len();
            pub fn index(self) -> usize { self as usize }
            pub fn label(self) -> &'static str {
                match self { $($name::$variant => $label),+ }
            }
        }
    };
}

labelled_enum! {
    /// Financial instruments.
    Instrument {
        Specie => "specie",
        BankNotes => "bank notes",
        Deposits => "deposits",
        Loans => "loans",
        Bonds => "bonds",
        Equity => "equity",
        TradeCredit => "trade credit",
    }
}

impl Instrument {
    /// Outside money has no issuer (gold and silver coin).
    pub fn is_outside(self) -> bool {
        matches!(self, Instrument::Specie)
    }
}

labelled_enum! {
    /// Income and expenditure flows: the rows of the transaction-flow matrix.
    Flow {
        Consumption => "consumption",
        Investment => "investment",
        GovernmentPurchases => "government purchases",
        Exports => "exports",
        Imports => "imports",
        Wages => "wages",
        Rent => "rent",
        Interest => "interest",
        Dividends => "dividends",
        Taxes => "taxes",
        Transfers => "transfers",
    }
}

impl Flow {
    /// Column name for the recorder, e.g. `flow.wages`.
    pub fn column(self) -> &'static str {
        match self {
            Flow::Consumption => "flow.consumption",
            Flow::Investment => "flow.investment",
            Flow::GovernmentPurchases => "flow.government_purchases",
            Flow::Exports => "flow.exports",
            Flow::Imports => "flow.imports",
            Flow::Wages => "flow.wages",
            Flow::Rent => "flow.rent",
            Flow::Interest => "flow.interest",
            Flow::Dividends => "flow.dividends",
            Flow::Taxes => "flow.taxes",
            Flow::Transfers => "flow.transfers",
        }
    }
}

/// What a payment is made with: an instrument and, for inside money, whose
/// liability it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Means {
    pub instrument: Instrument,
    pub issuer: Option<EntityId>,
}

impl Means {
    pub const SPECIE: Means = Means {
        instrument: Instrument::Specie,
        issuer: None,
    };

    /// A claim on `issuer`, e.g. `Means::claim(Instrument::Deposits, bank)`.
    pub fn claim(instrument: Instrument, issuer: EntityId) -> Self {
        Means {
            instrument,
            issuer: Some(issuer),
        }
    }
}

/// Today's flows: amount per (flow, sector). Receipts are positive, payments
/// negative. Stored sector by sector, so adding a sector just appends.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FlowMatrix {
    cells: Vec<Money>,
}

impl FlowMatrix {
    pub fn new(n_sectors: usize) -> Self {
        Self {
            cells: vec![Money::ZERO; n_sectors * Flow::COUNT],
        }
    }

    pub fn n_sectors(&self) -> usize {
        self.cells.len() / Flow::COUNT
    }

    fn ensure(&mut self, n_sectors: usize) {
        if self.n_sectors() < n_sectors {
            self.cells.resize(n_sectors * Flow::COUNT, Money::ZERO);
        }
    }

    fn add(&mut self, flow: Flow, sector: usize, amount: Money) {
        self.cells[sector * Flow::COUNT + flow.index()] += amount;
    }

    /// The entry for one flow and one sector (by index into the ledger's
    /// sector list). Zero for sectors this matrix has not seen.
    pub fn get(&self, flow: Flow, sector: usize) -> Money {
        self.cells
            .get(sector * Flow::COUNT + flow.index())
            .copied()
            .unwrap_or_default()
    }

    /// Sum across sectors. Zero in a consistent ledger.
    pub fn row_sum(&self, flow: Flow) -> Money {
        (0..self.n_sectors()).map(|s| self.get(flow, s)).sum()
    }

    /// A sector's net lending: receipts minus payments over all flows.
    pub fn column_sum(&self, sector: usize) -> Money {
        Flow::ALL.iter().map(|&f| self.get(f, sector)).sum()
    }

    /// The total amount of a flow (the sum of all receipts).
    pub fn gross(&self, flow: Flow) -> Money {
        (0..self.n_sectors())
            .map(|s| self.get(flow, s))
            .filter(|m| !m.is_negative())
            .sum()
    }

    /// Adds another matrix into this one (e.g. days into a year).
    pub fn accumulate(&mut self, other: &FlowMatrix) {
        self.ensure(other.n_sectors());
        for (mine, theirs) in self.cells.iter_mut().zip(&other.cells) {
            *mine += *theirs;
        }
    }

    pub fn is_zero(&self) -> bool {
        self.cells.iter().all(|m| m.is_zero())
    }
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum LedgerError {
    #[error("entity {0} is not registered in the ledger")]
    Unknown(EntityId),
    #[error("entity {0} is already registered")]
    Duplicate(EntityId),
    #[error("amount {0} is negative")]
    Negative(Money),
    #[error("{} is inside money and needs an issuer", .0.label())]
    MissingIssuer(Instrument),
    #[error("{} is outside money and has no issuer", .0.label())]
    UnexpectedIssuer(Instrument),
    #[error("{holder} holds {have} of {}, needs {need}", .instrument.label())]
    Insufficient {
        holder: EntityId,
        instrument: Instrument,
        have: Money,
        need: Money,
    },
    #[error("{0} cannot transact with itself")]
    SelfTransfer(EntityId),
    #[error("{0} and {1} are in different sectors")]
    SectorMismatch(EntityId, EntityId),
    #[error("split fraction {0} must be strictly between 0 and 1")]
    BadFraction(f64),
    #[error("ledger invariant broken: {0}")]
    Invariant(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct PosKey {
    holder: EntityId,
    instrument: Instrument,
    issuer: Option<EntityId>,
}

type Totals = [Money; Instrument::COUNT];

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ledger {
    sectors: Vec<Sector>,
    owner: HashMap<EntityId, usize>,
    /// Sorted by (holder, instrument, issuer), so one holder's positions are
    /// a contiguous range and iteration order is deterministic.
    held: BTreeMap<PosKey, Money>,
    /// Index of positions by issuer: (issuer, instrument, holder).
    issued: BTreeSet<(EntityId, Instrument, EntityId)>,
    assets: Vec<Totals>,
    liabilities: Vec<Totals>,
    /// Net financial assets each sector should have, built up from flows and
    /// outside money only. `check` compares it with a recount.
    expected_nfa: Vec<Money>,
    flows: FlowMatrix,
}

impl Ledger {
    pub fn new() -> Self {
        Self::default()
    }

    // ----- entities and sectors -------------------------------------------

    pub fn register(&mut self, id: EntityId, sector: Sector) -> Result<(), LedgerError> {
        if self.owner.contains_key(&id) {
            return Err(LedgerError::Duplicate(id));
        }
        let s = match self.sector_index(sector) {
            Some(s) => s,
            None => {
                self.sectors.push(sector);
                self.assets.push(Totals::default());
                self.liabilities.push(Totals::default());
                self.expected_nfa.push(Money::ZERO);
                self.flows.ensure(self.sectors.len());
                self.sectors.len() - 1
            }
        };
        self.owner.insert(id, s);
        Ok(())
    }

    pub fn is_registered(&self, id: EntityId) -> bool {
        self.owner.contains_key(&id)
    }

    pub fn sector_of(&self, id: EntityId) -> Option<Sector> {
        self.owner.get(&id).map(|&s| self.sectors[s])
    }

    /// Sectors in the order they were first registered (the flow matrix
    /// column order).
    pub fn sectors(&self) -> &[Sector] {
        &self.sectors
    }

    pub fn sector_index(&self, sector: Sector) -> Option<usize> {
        self.sectors.iter().position(|&s| s == sector)
    }

    fn sector_idx(&self, id: EntityId) -> Result<usize, LedgerError> {
        self.owner.get(&id).copied().ok_or(LedgerError::Unknown(id))
    }

    // ----- queries ----------------------------------------------------------

    /// How much of `means` `holder` holds.
    pub fn balance(&self, holder: EntityId, means: Means) -> Money {
        let key = PosKey {
            holder,
            instrument: means.instrument,
            issuer: means.issuer,
        };
        self.held.get(&key).copied().unwrap_or_default()
    }

    /// All positions held by `holder`, in a fixed order.
    pub fn holdings(&self, holder: EntityId) -> impl Iterator<Item = (Means, Money)> + '_ {
        let start = PosKey {
            holder,
            instrument: Instrument::ALL[0],
            issuer: None,
        };
        // `range(start..)` jumps straight to the holder's first position;
        // `take_while` stops at the next holder.
        self.held
            .range(start..)
            .take_while(move |(k, _)| k.holder == holder)
            .map(|(k, &amount)| {
                let means = Means {
                    instrument: k.instrument,
                    issuer: k.issuer,
                };
                (means, amount)
            })
    }

    /// (instrument, holder) of every claim issued by `issuer`.
    fn issued_by(&self, issuer: EntityId) -> impl Iterator<Item = (Instrument, EntityId)> + '_ {
        self.issued
            .range((issuer, Instrument::ALL[0], EntityId(0))..)
            .take_while(move |(i, _, _)| *i == issuer)
            .map(|&(_, instrument, holder)| (instrument, holder))
    }

    /// A sector's total holdings of an instrument (its assets).
    pub fn sector_assets(&self, sector: Sector, instrument: Instrument) -> Money {
        self.sector_index(sector)
            .map_or(Money::ZERO, |s| self.assets[s][instrument.index()])
    }

    /// A sector's total liabilities in an instrument.
    pub fn sector_liabilities(&self, sector: Sector, instrument: Instrument) -> Money {
        self.sector_index(sector)
            .map_or(Money::ZERO, |s| self.liabilities[s][instrument.index()])
    }

    /// Net financial assets: all assets minus all liabilities.
    pub fn sector_nfa(&self, sector: Sector) -> Money {
        self.sector_index(sector).map_or(Money::ZERO, |s| {
            self.assets[s].iter().copied().sum::<Money>()
                - self.liabilities[s].iter().copied().sum::<Money>()
        })
    }

    pub fn n_positions(&self) -> usize {
        self.held.len()
    }

    /// Flows recorded so far today.
    pub fn today(&self) -> &FlowMatrix {
        &self.flows
    }

    // ----- changes ----------------------------------------------------------

    /// Creates outside money (specie) in `holder`'s hands: opening balances,
    /// or newly mined gold. It raises net worth without a flow, and the
    /// consistency check accounts for it.
    pub fn endow(
        &mut self,
        holder: EntityId,
        instrument: Instrument,
        amount: Money,
    ) -> Result<(), LedgerError> {
        check_amount(amount)?;
        if !instrument.is_outside() {
            return Err(LedgerError::MissingIssuer(instrument));
        }
        let s = self.sector_idx(holder)?;
        if amount.is_zero() {
            return Ok(()); // like `pay`: nothing to record
        }
        let means = Means {
            instrument,
            issuer: None,
        };
        self.add_position(holder, means, amount);
        self.expected_nfa[s] += amount;
        Ok(())
    }

    /// A payment: `payer` gives `amount` of `means` to `payee` for `flow`.
    /// Atomic: on error nothing changes.
    pub fn pay(
        &mut self,
        flow: Flow,
        payer: EntityId,
        payee: EntityId,
        means: Means,
        amount: Money,
    ) -> Result<(), LedgerError> {
        check_amount(amount)?;
        if payer == payee {
            return Err(LedgerError::SelfTransfer(payer));
        }
        self.check_means(means)?;
        let ps = self.sector_idx(payer)?;
        let qs = self.sector_idx(payee)?;
        if amount.is_zero() {
            return Ok(());
        }
        self.can_give(payer, means, amount)?;
        self.move_claim(payer, payee, means, amount);
        self.flows.add(flow, ps, -amount);
        self.flows.add(flow, qs, amount);
        self.expected_nfa[ps] -= amount;
        self.expected_nfa[qs] += amount;
        Ok(())
    }

    /// A financial transaction at par: `a` gives `amount` of `a_gives` to `b`,
    /// and `b` gives `amount` of `b_gives` to `a`. Net worth is unchanged and
    /// no flow is recorded.
    ///
    /// Examples: a bank lends to a household (`a` = bank gives its own
    /// deposits, `b` = household gives its own loan note); the household
    /// repays (it gives back the bank's deposits, the bank returns the note,
    /// and both claims are extinguished). Atomic: on error nothing changes.
    pub fn exchange(
        &mut self,
        a: EntityId,
        b: EntityId,
        a_gives: Means,
        b_gives: Means,
        amount: Money,
    ) -> Result<(), LedgerError> {
        check_amount(amount)?;
        if a == b {
            return Err(LedgerError::SelfTransfer(a));
        }
        self.check_means(a_gives)?;
        self.check_means(b_gives)?;
        self.sector_idx(a)?;
        self.sector_idx(b)?;
        if amount.is_zero() {
            return Ok(());
        }
        // Check both legs before changing anything.
        self.can_give(a, a_gives, amount)?;
        self.can_give(b, b_gives, amount)?;
        self.move_claim(a, b, a_gives, amount);
        self.move_claim(b, a, b_gives, amount);
        Ok(())
    }

    /// Merges particle `absorbed` into `kept` (same sector): its holdings
    /// move to `kept`, claims on it become claims on `kept`, and claims
    /// between the two cancel. `absorbed` is unregistered.
    pub fn merge(&mut self, kept: EntityId, absorbed: EntityId) -> Result<(), LedgerError> {
        if kept == absorbed {
            return Err(LedgerError::SelfTransfer(kept));
        }
        if self.sector_idx(kept)? != self.sector_idx(absorbed)? {
            return Err(LedgerError::SectorMismatch(kept, absorbed));
        }
        // Collect first, then mutate: we cannot change a map while iterating
        // over it (the borrow checker stops us).
        let held: Vec<(Means, Money)> = self.holdings(absorbed).collect();
        for (means, amount) in held {
            self.sub_position(absorbed, means, amount);
            if means.issuer != Some(kept) {
                self.add_position(kept, means, amount);
            }
        }
        let issued: Vec<(Instrument, EntityId)> = self.issued_by(absorbed).collect();
        for (instrument, holder) in issued {
            let old = Means::claim(instrument, absorbed);
            let amount = self.balance(holder, old);
            self.sub_position(holder, old, amount);
            if holder != kept {
                self.add_position(holder, Means::claim(instrument, kept), amount);
            }
        }
        self.owner.remove(&absorbed);
        Ok(())
    }

    /// Splits `fraction` of `parent`'s positions (assets and liabilities)
    /// into a new entity `child` in the same sector. Amounts are rounded to
    /// whole mills, so nothing is created or lost.
    pub fn split(
        &mut self,
        parent: EntityId,
        child: EntityId,
        fraction: f64,
    ) -> Result<(), LedgerError> {
        if !(fraction > 0.0 && fraction < 1.0) {
            return Err(LedgerError::BadFraction(fraction));
        }
        let s = self.sector_idx(parent)?;
        self.register(child, self.sectors[s])?;
        let held: Vec<(Means, Money)> = self.holdings(parent).collect();
        for (means, amount) in held {
            let part = amount.scale(fraction);
            if !part.is_zero() {
                self.sub_position(parent, means, part);
                self.add_position(child, means, part);
            }
        }
        let issued: Vec<(Instrument, EntityId)> = self.issued_by(parent).collect();
        for (instrument, holder) in issued {
            let old = Means::claim(instrument, parent);
            let part = self.balance(holder, old).scale(fraction);
            if !part.is_zero() {
                self.sub_position(holder, old, part);
                self.add_position(holder, Means::claim(instrument, child), part);
            }
        }
        Ok(())
    }

    /// Ends the day: optionally checks the invariants, then hands back the
    /// day's flow matrix and starts a fresh one.
    pub fn close_day(&mut self, check: bool) -> Result<FlowMatrix, LedgerError> {
        if check {
            self.check()?;
        }
        let fresh = FlowMatrix::new(self.sectors.len());
        Ok(std::mem::replace(&mut self.flows, fresh))
    }

    /// Recounts everything from the positions and compares with the running
    /// totals and the flow record. O(number of positions).
    pub fn check(&self) -> Result<(), LedgerError> {
        let broken = |msg: String| Err(LedgerError::Invariant(msg));
        let n = self.sectors.len();
        let mut assets = vec![Totals::default(); n];
        let mut liabilities = vec![Totals::default(); n];
        let mut with_issuer = 0;
        for (k, &amount) in &self.held {
            if amount <= Money::ZERO {
                return broken(format!("{k:?} has non-positive amount {amount}"));
            }
            let Some(&hs) = self.owner.get(&k.holder) else {
                return broken(format!("holder of {k:?} is not registered"));
            };
            assets[hs][k.instrument.index()] += amount;
            if let Some(issuer) = k.issuer {
                let Some(&is) = self.owner.get(&issuer) else {
                    return broken(format!("issuer of {k:?} is not registered"));
                };
                liabilities[is][k.instrument.index()] += amount;
                if !self.issued.contains(&(issuer, k.instrument, k.holder)) {
                    return broken(format!("{k:?} missing from the issuer index"));
                }
                with_issuer += 1;
            }
        }
        if with_issuer != self.issued.len() {
            return broken("issuer index has stale entries".into());
        }
        if assets != self.assets || liabilities != self.liabilities {
            return broken("running totals differ from a recount".into());
        }
        for s in 0..n {
            let nfa = assets[s].iter().copied().sum::<Money>()
                - liabilities[s].iter().copied().sum::<Money>();
            if nfa != self.expected_nfa[s] {
                return broken(format!(
                    "{}: net financial assets {nfa} but flows imply {}",
                    self.sectors[s], self.expected_nfa[s]
                ));
            }
        }
        for &flow in Flow::ALL {
            let sum = self.flows.row_sum(flow);
            if !sum.is_zero() {
                return broken(format!("{} row sums to {sum}", flow.label()));
            }
        }
        Ok(())
    }

    // ----- internals --------------------------------------------------------

    fn check_means(&self, means: Means) -> Result<(), LedgerError> {
        match (means.instrument.is_outside(), means.issuer) {
            (true, Some(_)) => Err(LedgerError::UnexpectedIssuer(means.instrument)),
            (false, None) => Err(LedgerError::MissingIssuer(means.instrument)),
            (_, Some(issuer)) => self.sector_idx(issuer).map(|_| ()),
            (_, None) => Ok(()),
        }
    }

    /// Can `from` hand over `amount` of `means`? An issuer can always issue
    /// more of its own claims.
    fn can_give(&self, from: EntityId, means: Means, amount: Money) -> Result<(), LedgerError> {
        if means.issuer == Some(from) {
            return Ok(());
        }
        let have = self.balance(from, means);
        if have < amount {
            return Err(LedgerError::Insufficient {
                holder: from,
                instrument: means.instrument,
                have,
                need: amount,
            });
        }
        Ok(())
    }

    /// Moves a claim (feasibility already checked). Giving your own claim
    /// creates it; receiving a claim on yourself extinguishes it.
    fn move_claim(&mut self, from: EntityId, to: EntityId, means: Means, amount: Money) {
        if means.issuer != Some(from) {
            self.sub_position(from, means, amount);
        }
        if means.issuer != Some(to) {
            self.add_position(to, means, amount);
        }
    }

    fn add_position(&mut self, holder: EntityId, means: Means, amount: Money) {
        let key = PosKey {
            holder,
            instrument: means.instrument,
            issuer: means.issuer,
        };
        *self.held.entry(key).or_default() += amount;
        let i = means.instrument.index();
        self.assets[self.owner[&holder]][i] += amount;
        if let Some(issuer) = means.issuer {
            self.issued.insert((issuer, means.instrument, holder));
            self.liabilities[self.owner[&issuer]][i] += amount;
        }
    }

    fn sub_position(&mut self, holder: EntityId, means: Means, amount: Money) {
        let key = PosKey {
            holder,
            instrument: means.instrument,
            issuer: means.issuer,
        };
        let entry = self
            .held
            .get_mut(&key)
            .expect("callers check the position exists");
        *entry -= amount;
        debug_assert!(!entry.is_negative(), "position went negative: {key:?}");
        if entry.is_zero() {
            self.held.remove(&key);
            if let Some(issuer) = means.issuer {
                self.issued.remove(&(issuer, means.instrument, holder));
            }
        }
        let i = means.instrument.index();
        self.assets[self.owner[&holder]][i] -= amount;
        if let Some(issuer) = means.issuer {
            self.liabilities[self.owner[&issuer]][i] -= amount;
        }
    }
}

fn check_amount(amount: Money) -> Result<(), LedgerError> {
    if amount.is_negative() {
        Err(LedgerError::Negative(amount))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HH: EntityId = EntityId(1);
    const HH2: EntityId = EntityId(2);
    const FIRM: EntityId = EntityId(3);
    const BANK: EntityId = EntityId(4);
    const GOV: EntityId = EntityId(5);
    const STATE: EntityId = EntityId(6);

    fn usd(d: f64) -> Money {
        Money::from_dollars(d)
    }

    fn ledger() -> Ledger {
        let mut l = Ledger::new();
        l.register(HH, Sector::Households).unwrap();
        l.register(HH2, Sector::Households).unwrap();
        l.register(FIRM, Sector::Producers).unwrap();
        l.register(BANK, Sector::Banks).unwrap();
        l.register(GOV, Sector::Government(JurisdictionId(0)))
            .unwrap();
        l.register(STATE, Sector::Government(JurisdictionId(1)))
            .unwrap();
        l.endow(HH, Instrument::Specie, usd(100.0)).unwrap();
        l.endow(FIRM, Instrument::Specie, usd(500.0)).unwrap();
        l
    }

    #[test]
    fn payment_moves_specie_and_records_flows() {
        let mut l = ledger();
        l.pay(Flow::Wages, FIRM, HH, Means::SPECIE, usd(40.0))
            .unwrap();
        assert_eq!(l.balance(HH, Means::SPECIE), usd(140.0));
        assert_eq!(l.balance(FIRM, Means::SPECIE), usd(460.0));
        let hs = l.sector_index(Sector::Households).unwrap();
        assert_eq!(l.today().get(Flow::Wages, hs), usd(40.0));
        assert_eq!(l.today().gross(Flow::Wages), usd(40.0));
        l.check().unwrap();
    }

    #[test]
    fn failed_payment_changes_nothing() {
        let mut l = ledger();
        let before = l.clone();
        let err = l
            .pay(Flow::Consumption, HH, FIRM, Means::SPECIE, usd(1000.0))
            .unwrap_err();
        assert!(matches!(err, LedgerError::Insufficient { .. }));
        assert_eq!(l, before);
        assert!(l.pay(Flow::Taxes, HH, HH, Means::SPECIE, usd(1.0)).is_err());
        assert!(
            l.pay(Flow::Taxes, HH, GOV, Means::SPECIE, usd(-1.0))
                .is_err()
        );
        assert!(
            l.pay(
                Flow::Taxes,
                HH,
                GOV,
                Means::claim(Instrument::Specie, BANK),
                usd(1.0)
            )
            .is_err()
        );
        assert_eq!(l, before);
    }

    #[test]
    fn loan_and_repayment_keep_net_worth() {
        let mut l = ledger();
        let deposits = Means::claim(Instrument::Deposits, BANK);
        let note = Means::claim(Instrument::Loans, HH);
        // The bank lends $200 by crediting a deposit.
        l.exchange(BANK, HH, deposits, note, usd(200.0)).unwrap();
        assert_eq!(l.balance(HH, deposits), usd(200.0));
        assert_eq!(l.balance(BANK, note), usd(200.0));
        assert_eq!(l.sector_nfa(Sector::Households), usd(100.0));
        assert_eq!(l.sector_nfa(Sector::Banks), Money::ZERO);
        // The household spends some deposits: the firm now holds them.
        l.pay(Flow::Consumption, HH, FIRM, deposits, usd(50.0))
            .unwrap();
        // The household pays interest with deposits at the same bank:
        // the bank's liability simply shrinks.
        l.pay(Flow::Interest, HH, BANK, deposits, usd(10.0))
            .unwrap();
        assert_eq!(
            l.sector_liabilities(Sector::Banks, Instrument::Deposits),
            usd(190.0)
        );
        // Repay $140 of principal: both claims are extinguished.
        l.exchange(HH, BANK, deposits, note, usd(140.0)).unwrap();
        assert_eq!(l.balance(HH, deposits), Money::ZERO);
        assert_eq!(l.balance(BANK, note), usd(60.0));
        l.check().unwrap();
    }

    #[test]
    fn bank_pays_with_its_own_deposits() {
        let mut l = ledger();
        let deposits = Means::claim(Instrument::Deposits, BANK);
        l.pay(Flow::Wages, BANK, HH, deposits, usd(30.0)).unwrap();
        assert_eq!(l.sector_nfa(Sector::Banks), usd(-30.0));
        l.check().unwrap();
    }

    #[test]
    fn jurisdictions_are_separate_sectors() {
        let mut l = ledger();
        l.pay(Flow::Taxes, HH, GOV, Means::SPECIE, usd(5.0))
            .unwrap();
        l.pay(Flow::Taxes, HH, STATE, Means::SPECIE, usd(3.0))
            .unwrap();
        l.pay(Flow::Transfers, GOV, STATE, Means::SPECIE, usd(2.0))
            .unwrap();
        let fed = Sector::Government(JurisdictionId(0));
        let state = Sector::Government(JurisdictionId(1));
        assert_eq!(l.sector_assets(fed, Instrument::Specie), usd(3.0));
        assert_eq!(l.sector_assets(state, Instrument::Specie), usd(5.0));
        let flows = l.close_day(true).unwrap();
        let si = l.sector_index(state).unwrap();
        assert_eq!(flows.column_sum(si), usd(5.0));
        assert!(l.today().is_zero(), "a new day starts empty");
    }

    #[test]
    fn merge_moves_everything_and_cancels_internal_claims() {
        let mut l = ledger();
        let deposits = Means::claim(Instrument::Deposits, BANK);
        l.exchange(
            BANK,
            HH2,
            deposits,
            Means::claim(Instrument::Loans, HH2),
            usd(80.0),
        )
        .unwrap();
        // HH lends $20 to HH2 (informal credit).
        l.exchange(
            HH,
            HH2,
            Means::SPECIE,
            Means::claim(Instrument::Loans, HH2),
            usd(20.0),
        )
        .unwrap();
        let nfa = l.sector_nfa(Sector::Households);
        l.merge(HH, HH2).unwrap();
        assert!(!l.is_registered(HH2));
        assert_eq!(l.balance(HH, Means::SPECIE), usd(100.0));
        assert_eq!(l.balance(HH, deposits), usd(80.0));
        // The bank's claim on HH2 is now a claim on HH ...
        assert_eq!(
            l.balance(BANK, Means::claim(Instrument::Loans, HH)),
            usd(80.0)
        );
        // ... and HH's claim on HH2 has cancelled out.
        assert_eq!(
            l.sector_assets(Sector::Households, Instrument::Loans),
            Money::ZERO
        );
        assert_eq!(l.sector_nfa(Sector::Households), nfa);
        l.check().unwrap();
        assert!(matches!(
            l.merge(HH, FIRM),
            Err(LedgerError::SectorMismatch(..))
        ));
    }

    #[test]
    fn split_divides_assets_and_liabilities_exactly() {
        let mut l = ledger();
        let note = Means::claim(Instrument::Loans, HH);
        l.exchange(
            BANK,
            HH,
            Means::claim(Instrument::Deposits, BANK),
            note,
            usd(33.333),
        )
        .unwrap();
        let child = EntityId(99);
        l.split(HH, child, 1.0 / 3.0).unwrap();
        let specie = l.balance(HH, Means::SPECIE) + l.balance(child, Means::SPECIE);
        assert_eq!(specie, usd(100.0));
        assert_eq!(l.balance(child, Means::SPECIE), usd(33.333));
        let owed = l.balance(BANK, note) + l.balance(BANK, Means::claim(Instrument::Loans, child));
        assert_eq!(owed, usd(33.333));
        assert_eq!(l.sector_of(child), Some(Sector::Households));
        l.check().unwrap();
    }

    #[test]
    fn check_catches_tampering() {
        let mut l = ledger();
        l.assets[0][0] += usd(1.0);
        assert!(matches!(l.check(), Err(LedgerError::Invariant(_))));
    }

    mod props {
        use proptest::prelude::*;

        use super::*;

        /// Random operations; indexes pick among the live entities.
        #[derive(Debug, Clone)]
        enum Op {
            Pay {
                flow: usize,
                from: usize,
                to: usize,
                bank_money: bool,
                dollars: u32,
            },
            Lend {
                to: usize,
                dollars: u32,
            },
            Repay {
                from: usize,
                dollars: u32,
            },
            Merge {
                a: usize,
                b: usize,
            },
            Split {
                who: usize,
                pct: u8,
            },
        }

        fn op() -> impl Strategy<Value = Op> {
            prop_oneof![
                (
                    0..Flow::COUNT,
                    0..8usize,
                    0..8usize,
                    any::<bool>(),
                    0..300u32
                )
                    .prop_map(|(flow, from, to, bank_money, dollars)| Op::Pay {
                        flow,
                        from,
                        to,
                        bank_money,
                        dollars
                    }),
                (0..8usize, 0..300u32).prop_map(|(to, dollars)| Op::Lend { to, dollars }),
                (0..8usize, 0..300u32).prop_map(|(from, dollars)| Op::Repay { from, dollars }),
                (0..8usize, 0..8usize).prop_map(|(a, b)| Op::Merge { a, b }),
                (0..8usize, 1..100u8).prop_map(|(who, pct)| Op::Split { who, pct }),
            ]
        }

        proptest! {
            #[test]
            fn invariants_hold_under_random_operations(ops in prop::collection::vec(op(), 1..60)) {
                let mut l = ledger();
                let mut households = vec![HH, HH2];
                let mut next_id = 100;
                let total_specie = |l: &Ledger| -> Money {
                    l.sectors().iter().map(|&s| l.sector_assets(s, Instrument::Specie)).sum()
                };
                let specie0 = total_specie(&l);
                for op in ops {
                    let mut everyone = households.clone();
                    everyone.extend([FIRM, BANK, GOV, STATE]);
                    let pick = |i: usize| everyone[i % everyone.len()];
                    let before = l.clone();
                    let result = match op {
                        Op::Pay { flow, from, to, bank_money, dollars } => {
                            let means = if bank_money {
                                Means::claim(Instrument::Deposits, BANK)
                            } else {
                                Means::SPECIE
                            };
                            l.pay(Flow::ALL[flow], pick(from), pick(to), means, usd(dollars.into()))
                        }
                        Op::Lend { to, dollars } => {
                            let who = pick(to);
                            l.exchange(BANK, who, Means::claim(Instrument::Deposits, BANK),
                                Means::claim(Instrument::Loans, who), usd(dollars.into()))
                        }
                        Op::Repay { from, dollars } => {
                            let who = pick(from);
                            l.exchange(who, BANK, Means::claim(Instrument::Deposits, BANK),
                                Means::claim(Instrument::Loans, who), usd(dollars.into()))
                        }
                        Op::Merge { a, b } => {
                            let (ka, kb) = (households[a % households.len()], households[b % households.len()]);
                            let r = l.merge(ka, kb);
                            if r.is_ok() { households.retain(|&h| h != kb); }
                            r
                        }
                        Op::Split { who, pct } => {
                            let parent = households[who % households.len()];
                            let child = EntityId(next_id);
                            next_id += 1;
                            let r = l.split(parent, child, f64::from(pct) / 100.0);
                            if r.is_ok() { households.push(child); }
                            r
                        }
                    };
                    if result.is_err() {
                        prop_assert_eq!(&l, &before, "a failed operation must change nothing");
                    }
                    prop_assert!(l.check().is_ok(), "{:?}", l.check());
                    prop_assert_eq!(total_specie(&l), specie0);
                }
            }
        }
    }
}
