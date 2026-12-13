//! Which public holidays each German state has, as a table.
//!
//! The table follows the public holidays of the Python `holidays` library, version 0.89,
//! `holidays/countries/germany.py`. That library has no holidays before 1991 or after 2100,
//! and neither does this table. Holidays it files under the catholic category, which the
//! Python app does not ask for, are left out: Mariä Himmelfahrt in BY, and Fronleichnam in
//! SN and TH.

use std::ops::RangeInclusive;

use chrono::{Datelike, NaiveDate, Weekday};

use super::State::{self, *};
use crate::i18n::Lang;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Holiday {
    NewYear,
    Epiphany,
    WomensDay,
    GoodFriday,
    EasterSunday,
    EasterMonday,
    LaborDay,
    LiberationDay75,
    LiberationDay80,
    AscensionDay,
    WhitSunday,
    WhitMonday,
    CorpusChristi,
    UprisingDay75,
    AssumptionDay,
    WorldChildrensDay,
    GermanUnityDay,
    ReformationDay,
    AllSaintsDay,
    RepentanceDay,
    ChristmasDay,
    SecondChristmasDay,
}

impl Holiday {
    /// The name in `lang`. The English names are the `en_US` translations of the library.
    pub(super) fn name(self, lang: Lang) -> &'static str {
        use Holiday::*;
        let (de, en) = match self {
            NewYear => ("Neujahr", "New Year's Day"),
            Epiphany => ("Heilige Drei Könige", "Epiphany"),
            WomensDay => ("Frauentag", "Women's Day"),
            GoodFriday => ("Karfreitag", "Good Friday"),
            EasterSunday => ("Ostersonntag", "Easter Sunday"),
            EasterMonday => ("Ostermontag", "Easter Monday"),
            LaborDay => ("Erster Mai", "Labor Day"),
            LiberationDay75 => (
                "75. Jahrestag der Befreiung vom Nationalsozialismus und der Beendigung des Zweiten Weltkriegs in Europa",
                "75th anniversary of the liberation from Nazism and the end of the Second World War in Europe",
            ),
            LiberationDay80 => (
                "80. Jahrestag der Befreiung vom Nationalsozialismus und der Beendigung des Zweiten Weltkriegs in Europa",
                "80th anniversary of the liberation from Nazism and the end of the Second World War in Europe",
            ),
            AscensionDay => ("Christi Himmelfahrt", "Ascension Day"),
            WhitSunday => ("Pfingstsonntag", "Whit Sunday"),
            WhitMonday => ("Pfingstmontag", "Whit Monday"),
            CorpusChristi => ("Fronleichnam", "Corpus Christi"),
            UprisingDay75 => (
                "75. Jahrestag des Aufstandes vom 17. Juni 1953",
                "75th anniversary of the East German uprising of 1953",
            ),
            AssumptionDay => ("Mariä Himmelfahrt", "Assumption Day"),
            WorldChildrensDay => ("Weltkindertag", "World Children's Day"),
            GermanUnityDay => ("Tag der Deutschen Einheit", "German Unity Day"),
            ReformationDay => ("Reformationstag", "Reformation Day"),
            AllSaintsDay => ("Allerheiligen", "All Saints' Day"),
            RepentanceDay => ("Buß- und Bettag", "Repentance and Prayer Day"),
            ChristmasDay => ("Erster Weihnachtstag", "Christmas Day"),
            SecondChristmasDay => ("Zweiter Weihnachtstag", "Second Day of Christmas"),
        };
        match lang {
            Lang::De => de,
            Lang::En => en,
        }
    }

    fn falls_on(self, date: NaiveDate, easter_sunday: NaiveDate) -> bool {
        use Holiday::*;
        let fixed = |month, day| date.month() == month && date.day() == day;
        let easter = |days| (date - easter_sunday).num_days() == days;
        match self {
            NewYear => fixed(1, 1),
            Epiphany => fixed(1, 6),
            WomensDay => fixed(3, 8),
            GoodFriday => easter(-2),
            EasterSunday => easter(0),
            EasterMonday => easter(1),
            LaborDay => fixed(5, 1),
            LiberationDay75 | LiberationDay80 => fixed(5, 8),
            AscensionDay => easter(39),
            WhitSunday => easter(49),
            WhitMonday => easter(50),
            CorpusChristi => easter(60),
            UprisingDay75 => fixed(6, 17),
            AssumptionDay => fixed(8, 15),
            WorldChildrensDay => fixed(9, 20),
            GermanUnityDay => fixed(10, 3),
            ReformationDay => fixed(10, 31),
            AllSaintsDay => fixed(11, 1),
            // The Wednesday on or before 22 November.
            RepentanceDay => {
                date.month() == 11
                    && date.weekday() == Weekday::Wed
                    && (16..=22).contains(&date.day())
            }
            ChristmasDay => fixed(12, 25),
            SecondChristmasDay => fixed(12, 26),
        }
    }
}

struct Rule {
    holiday: Holiday,
    /// One bit per state, at the state's discriminant.
    states: u16,
    years: RangeInclusive<i32>,
}

const FIRST_YEAR: i32 = 1991;
const LAST_YEAR: i32 = 2100;
const ALL: &[State] = &State::ALL;

const fn rule(holiday: Holiday, states: &[State], years: RangeInclusive<i32>) -> Rule {
    let mut bits = 0;
    let mut i = 0;
    while i < states.len() {
        bits |= 1 << states[i] as u16;
        i += 1;
    }
    Rule {
        holiday,
        states: bits,
        years,
    }
}

const fn always(holiday: Holiday, states: &[State]) -> Rule {
    rule(holiday, states, FIRST_YEAR..=LAST_YEAR)
}

const fn from(holiday: Holiday, states: &[State], first: i32) -> Rule {
    rule(holiday, states, first..=LAST_YEAR)
}

const fn only(holiday: Holiday, states: &[State], year: i32) -> Rule {
    rule(holiday, states, year..=year)
}

const RULES: &[Rule] = {
    use Holiday::*;
    &[
        always(NewYear, ALL),
        always(Epiphany, &[BW, BY, ST]),
        from(WomensDay, &[BE], 2019),
        from(WomensDay, &[MV], 2023),
        always(GoodFriday, ALL),
        always(EasterSunday, &[BB]),
        always(EasterMonday, ALL),
        always(LaborDay, ALL),
        only(LiberationDay75, &[BE], 2020),
        only(LiberationDay80, &[BE], 2025),
        always(AscensionDay, ALL),
        always(WhitSunday, &[BB]),
        always(WhitMonday, ALL),
        always(CorpusChristi, &[BW, BY, HE, NW, RP, SL]),
        only(UprisingDay75, &[BE], 2028),
        always(AssumptionDay, &[SL]),
        from(WorldChildrensDay, &[TH], 2019),
        always(GermanUnityDay, ALL),
        always(ReformationDay, &[BB, MV, SN, ST, TH]),
        from(ReformationDay, &[HB, HH, NI, SH], 2018),
        only(ReformationDay, ALL, 2017),
        always(AllSaintsDay, &[BW, BY, NW, RP, SL]),
        rule(RepentanceDay, ALL, FIRST_YEAR..=1994),
        from(RepentanceDay, &[SN], 1995),
        always(ChristmasDay, ALL),
        always(SecondChristmasDay, ALL),
    ]
};

/// The holidays of `state` on `date`, in table order. A holiday that two rules give, such
/// as Reformationstag 2017 in BB, appears twice.
pub(super) fn holidays_on(state: State, date: NaiveDate) -> impl Iterator<Item = Holiday> {
    let year = date.year();
    let easter = easter_sunday(year);
    RULES
        .iter()
        .filter(move |r| {
            r.years.contains(&year)
                && r.states & 1 << state as u16 != 0
                && r.holiday.falls_on(date, easter)
        })
        .map(|r| r.holiday)
}

/// Western Easter Sunday in the Gregorian calendar, by the anonymous Gregorian algorithm in
/// Meeus, "Astronomical Algorithms". Correct from 1583, and a valid date for any year.
fn easter_sunday(year: i32) -> NaiveDate {
    let a = year.rem_euclid(19);
    let (b, c) = (year.div_euclid(100), year.rem_euclid(100));
    let (d, e) = (b.div_euclid(4), b.rem_euclid(4));
    let f = (b + 8).div_euclid(25);
    let g = (b - f + 1).div_euclid(3);
    let h = (19 * a + b - d - g + 15).rem_euclid(30);
    let (i, k) = (c / 4, c % 4);
    let l = (32 + 2 * e + 2 * i - h - k).rem_euclid(7);
    let m = (a + 11 * h + 22 * l) / 451;
    let n = h + l - 7 * m + 114;
    let (month, day) = (n / 31, n % 31 + 1);
    NaiveDate::from_ymd_opt(year, month.unsigned_abs(), day.unsigned_abs())
        .expect("n is 107 to 149: 15 March to 26 April")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easter_matches_the_published_table_from_1900_to_2100() {
        let table: Vec<NaiveDate> = include_str!("easter_1900_2100.txt")
            .lines()
            .filter(|line| !line.starts_with('#'))
            .map(|line| line.parse().expect("YYYY-MM-DD"))
            .collect();
        let years: Vec<i32> = table.iter().map(NaiveDate::year).collect();
        assert_eq!(years, (1900..=2100).collect::<Vec<_>>());
        for expected in table {
            assert_eq!(easter_sunday(expected.year()), expected);
        }
    }
}
