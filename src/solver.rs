use std::{cmp::Ordering, collections::BinaryHeap};

struct Candidate<Domain> {
    upper_bound: f64,
    domain: Domain,
}

impl<Domain> PartialEq for Candidate<Domain> {
    fn eq(&self, other: &Self) -> bool {
        self.upper_bound == other.upper_bound
    }
}

impl<Domain> Eq for Candidate<Domain> {}

impl<Domain> PartialOrd for Candidate<Domain> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl<Domain> Ord for Candidate<Domain> {
    fn cmp(&self, other: &Self) -> Ordering {
        self.upper_bound.partial_cmp(&other.upper_bound).unwrap()
    }
}

pub fn solve<const K: usize, Domain>(
    domains: impl Iterator<Item = Domain>,
    upper_bound: f64,
    mut calc_upper_bound: impl FnMut(&Domain, f64) -> f64,
    mut do_split: impl FnMut(&Domain) -> [Domain; K],
    mut is_good_enough: impl FnMut(&Domain) -> bool,
    mut progress: impl FnMut(f64),
) -> (f64, Domain) {
    let mut space = BinaryHeap::from_iter(domains.map(|domain| {
        let upper_bound = calc_upper_bound(&domain, upper_bound);
        Candidate {
            upper_bound,
            domain,
        }
    }));
    loop {
        let Candidate {
            upper_bound,
            domain,
        } = space.pop().unwrap();
        progress(upper_bound);
        if is_good_enough(&domain) {
            return (upper_bound, domain);
        }

        for domain in do_split(&domain) {
            space.push(Candidate {
                upper_bound: calc_upper_bound(&domain, upper_bound),
                domain,
            });
        }
    }
}
