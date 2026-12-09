// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Each private element's Private Creator (requirement 3.4).

use std::collections::HashMap;

use crate::{DataSet, Value};

/// Sets `private_creator` on every private element (gggg,xx00–xxFF), xx ≥
/// 0x10, of an odd group in `data_set`, from its reservation (gggg,00xx) in
/// the same data set. A reservation may come before or after its elements.
/// Elements of nested items are left alone: each item's data set is resolved
/// on its own.
pub(crate) fn assign_private_creators(data_set: &mut DataSet) {
    let mut creators: HashMap<u32, String> = HashMap::new();
    for element in &data_set.elements {
        let (group, number) = (element.tag >> 16, element.tag & 0xFFFF);
        if group % 2 == 1
            && (0x0010..=0x00FF).contains(&number)
            && let Value::Bytes(bytes) = &element.value
        {
            creators.entry(element.tag).or_insert_with(|| {
                String::from_utf8_lossy(bytes)
                    .trim_end_matches(['\0', ' '])
                    .trim_start_matches(' ')
                    .to_owned()
            });
        }
    }
    // With no reservation left, as after one is removed, every private
    // element of the data set is unnamed.
    for element in &mut data_set.elements {
        let (group, number) = (element.tag >> 16, element.tag & 0xFFFF);
        if group % 2 == 1 && number >= 0x1000 {
            let reservation = group << 16 | number >> 8;
            element.private_creator = creators.get(&reservation).cloned();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Element, HeaderForm, Length, Vr};

    fn element(tag: u32, value: &[u8]) -> Element {
        Element {
            tag,
            vr: Vr::LO,
            form: HeaderForm::Implicit,
            length: Length::Defined(value.len() as u32),
            value: Value::Bytes(value.to_vec()),
            private_creator: None,
            offset: 0,
        }
    }

    fn creators(data_set: &DataSet) -> Vec<(u32, Option<&str>)> {
        data_set
            .elements
            .iter()
            .map(|e| (e.tag, e.private_creator.as_deref()))
            .collect()
    }

    #[test]
    fn each_block_takes_its_own_reservation_wherever_it_is() {
        let mut data_set = DataSet {
            elements: vec![
                element(0x0029_1001, b"A"),
                element(0x0029_0010, b"ACME RT 1.0 "),
                element(0x0029_0011, b"OTHER\0"),
                element(0x0029_1101, b"B"),
                element(0x0029_1201, b"C"),
                element(0x0010_0010, b"X"),
            ],
        };
        assign_private_creators(&mut data_set);
        assert_eq!(
            creators(&data_set),
            [
                (0x0029_1001, Some("ACME RT 1.0")),
                (0x0029_0010, None),
                (0x0029_0011, None),
                (0x0029_1101, Some("OTHER")),
                (0x0029_1201, None),
                (0x0010_0010, None),
            ]
        );
    }

    #[test]
    fn a_reservation_in_another_group_does_not_count() {
        let mut data_set = DataSet {
            elements: vec![
                element(0x0031_0010, b"ACME RT 1.0 "),
                element(0x0029_1001, b"A"),
            ],
        };
        assign_private_creators(&mut data_set);
        assert_eq!(data_set.elements[1].private_creator, None);
    }
}
