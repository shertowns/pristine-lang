//! Compare two checked wire contracts across independently interned package graphs.
use super::*;

#[derive(Default)]
struct Compared {
    records_and_enums: HashSet<(usize, usize)>,
    containers: HashSet<(usize, usize)>,
}

impl Remote {
    pub(crate) fn agrees_with(&self, left: &Module, peer: &Remote, right: &Module) -> bool {
        (
            self.bytes,
            self.depth,
            self.elements,
            self.rate,
            self.seconds,
        ) == (
            peer.bytes,
            peer.depth,
            peer.elements,
            peer.rate,
            peer.seconds,
        ) && equal_types(
            left,
            self.request,
            right,
            peer.request,
            &mut Compared::default(),
        )
    }
}

fn equal_fields(
    left: &Module,
    a: &nominal::Fields,
    right: &Module,
    b: &nominal::Fields,
    visited: &mut Compared,
) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|((an, at), (bn, bt))| {
            an.text == bn.text && equal_types(left, *at, right, *bt, visited)
        })
}

fn equal_types(left: &Module, a: Type, right: &Module, b: Type, visited: &mut Compared) -> bool {
    match (a, b) {
        (Type::Nominal(x), Type::Nominal(y)) => {
            !visited.records_and_enums.insert((x, y))
                || match (&left.declarations[x].shape, &right.declarations[y].shape) {
                    (Shape::Record(xs), Shape::Record(ys)) => {
                        equal_fields(left, xs, right, ys, visited)
                    }
                    (Shape::Enum(xs), Shape::Enum(ys)) => {
                        xs.len() == ys.len()
                            && xs.iter().zip(ys).all(|((xn, xf), (yn, yf))| {
                                xn.text == yn.text && equal_fields(left, xf, right, yf, visited)
                            })
                    }
                    _ => false,
                }
        }
        (Type::Applied(x), Type::Applied(y)) => {
            !visited.containers.insert((x, y))
                || match (&left.applied[x], &right.applied[y]) {
                    (Applied::Array(x), Applied::Array(y))
                    | (Applied::Option(x), Applied::Option(y)) => {
                        equal_types(left, *x, right, *y, visited)
                    }
                    (Applied::Map(a, b), Applied::Map(c, d))
                    | (Applied::Result(a, b), Applied::Result(c, d)) => {
                        equal_types(left, *a, right, *c, visited)
                            && equal_types(left, *b, right, *d, visited)
                    }
                    (Applied::Tuple(xs), Applied::Tuple(ys)) => {
                        xs.len() == ys.len()
                            && xs
                                .iter()
                                .zip(ys)
                                .all(|(x, y)| equal_types(left, *x, right, *y, visited))
                    }
                    _ => false,
                }
        }
        _ => a == b,
    }
}
