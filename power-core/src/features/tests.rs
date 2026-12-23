use super::*;

/// Two BMS drivers, so the group's rule has something to refuse.
static TWO_BMS: [Feature; 3] = [
    Feature {
        id: "telegram",
        title: "Telegram",
        group: None,
        needs: &[Base::Tls, Base::Texts],
        variables: &["BOT_TOKEN"],
        cost: Some(Cost {
            flash_kb: 100,
            heap_kb: 30,
        }),
    },
    Feature {
        id: "bms-a",
        title: "A",
        group: Some(Group::Bms),
        needs: &[Base::Bluetooth],
        variables: &["BMS_ADDRESS"],
        cost: Some(Cost {
            flash_kb: 10,
            heap_kb: 2,
        }),
    },
    Feature {
        id: "bms-b",
        title: "B",
        group: Some(Group::Bms),
        needs: &[Base::Uart],
        variables: &[],
        cost: None,
    },
];

#[test]
fn the_full_set_is_what_every_device_had_before() {
    let full = Set::full();
    assert_eq!(full.list(), "telegram,mqtt,remote,bms-jk");
    assert_eq!(Set::parse(&full.list()), Ok(full));
}

#[test]
fn the_full_set_has_no_inverter() {
    assert!(Group::Bms.in_full());
    assert!(!Group::Inverter.in_full());
}

#[test]
fn the_full_set_takes_the_first_of_each_group() {
    assert_eq!(Set::full_of(&TWO_BMS).list(), "telegram,bms-a");
}

#[test]
fn a_list_is_read_in_catalog_order_whatever_its_own() {
    let set = Set::parse(" bms-jk, telegram ,,telegram").unwrap();
    assert_eq!(set.list(), "telegram,bms-jk");
    let ids: Vec<&str> = set.features().map(|f| f.id).collect();
    assert_eq!(ids, ["telegram", "bms-jk"]);
    assert!(set.has("bms-jk"));
    assert!(!set.has("mqtt"));
    assert_eq!(Set::parse("").unwrap().list(), "");
}

#[test]
fn an_unknown_feature_is_refused_by_name() {
    let error = Set::parse("telegram,lora").unwrap_err();
    assert_eq!(error, Error::Unknown("lora".into()));
    assert_eq!(error.to_string(), "невідома фіча «lora»");
}

#[test]
fn a_group_takes_one_feature_at_most() {
    let error = Set::parse_of(&TWO_BMS, "bms-a,telegram,bms-b").unwrap_err();
    assert_eq!(
        error,
        Error::SameGroup {
            group: Group::Bms,
            first: "bms-a",
            second: "bms-b"
        }
    );
    assert_eq!(
        error.to_string(),
        "BMS: можна лише одну з «bms-a» і «bms-b»"
    );
    assert!(Set::parse_of(&TWO_BMS, "bms-b,bms-b").is_ok());
}

#[test]
fn bases_come_with_what_needs_them_each_once() {
    let set = Set::parse("remote,telegram,bms-jk").unwrap();
    assert_eq!(set.bases(), vec![Base::Tls, Base::Texts, Base::Bluetooth]);
    assert_eq!(
        set.cargo_features(),
        vec!["telegram", "remote", "bms-jk", "tls", "texts", "bluetooth"]
    );
    assert_eq!(
        set.sdkconfig(),
        vec!["sdkconfig.defaults", "sdkconfig.bluetooth"]
    );
}

#[test]
fn no_bluetooth_driver_no_bluetooth() {
    let set = Set::parse("mqtt").unwrap();
    assert_eq!(set.bases(), vec![]);
    assert_eq!(set.cargo_features(), vec!["mqtt"]);
    assert_eq!(set.sdkconfig(), vec!["sdkconfig.defaults"]);
}

#[test]
fn a_variable_needs_its_feature_in_the_build() {
    let set = Set::parse("telegram").unwrap();
    assert_eq!(set.allows("BOT_TOKEN"), Ok(()));
    assert_eq!(set.allows("WIFI_SSID"), Ok(()), "the base's own");
    let error = set.allows("BMS_ADDRESS").unwrap_err();
    assert_eq!(
        error,
        Error::Without {
            variable: "BMS_ADDRESS".into(),
            feature: "bms-jk"
        }
    );
    assert_eq!(
        error.to_string(),
        "BMS_ADDRESS потрібна лише з фічею «bms-jk»"
    );
}

#[test]
fn a_variable_every_driver_of_a_group_takes_goes_with_any_of_them() {
    let ant = Set::parse("bms-ant").unwrap();
    assert_eq!(ant.allows("BMS_ADDRESS"), Ok(()));
    assert_eq!(ant.allows("BMS_NAME"), Ok(()));
    assert!(Set::parse("bms-probe")
        .unwrap()
        .allows("BMS_ADDRESS")
        .is_err());
}

#[test]
fn every_base_is_counted_once_in_the_cost() {
    let cost = |id: &str| CATALOG.iter().find(|f| f.id == id).unwrap().cost.unwrap();
    let (telegram, remote) = (cost("telegram"), cost("remote"));
    let (tls, texts) = (Base::Tls.cost().unwrap(), Base::Texts.cost().unwrap());
    let both = Set::parse("telegram,remote").unwrap().cost().unwrap();
    assert_eq!(
        both,
        Cost {
            flash_kb: telegram.flash_kb + remote.flash_kb + tls.flash_kb + texts.flash_kb,
            heap_kb: telegram.heap_kb + remote.heap_kb + tls.heap_kb + texts.heap_kb,
        }
    );
    // A part unmeasured (a UART driver) leaves the cost unknown...
    let set = Set::parse_of(&TWO_BMS, "telegram,bms-b").unwrap();
    assert_eq!(set.cost(), None);
    // ...and with no feature it is nothing at all.
    let none = Set::parse_of(&TWO_BMS, "").unwrap();
    assert_eq!(
        none.cost(),
        Some(Cost {
            flash_kb: 0,
            heap_kb: 0
        })
    );
}

#[test]
fn the_budget_needs_every_part_measured() {
    const BASE: BaseCost = BaseCost {
        flash_kb: 1_000,
        free_heap_kb: 100,
    };
    let none = Set::parse_of(&TWO_BMS, "").unwrap();
    assert_eq!(Budget::of(&none, None), None, "base unmeasured");
    let budget = Budget::of(&none, Some(BASE)).unwrap();
    assert_eq!(
        budget,
        Budget {
            flash_kb: 1_000,
            flash_limit_kb: FLASH_SLOT_KB - FLASH_RESERVE_KB,
            heap_kb: 0,
            heap_limit_kb: 100 - HEAP_RESERVE_KB,
        }
    );
    assert!(budget.fits());
    let unmeasured = Set::parse_of(&TWO_BMS, "bms-b").unwrap();
    assert_eq!(Budget::of(&unmeasured, Some(BASE)), None);
    // The image grows by what the features and their bases cost.
    let bms = Set::parse_of(&TWO_BMS, "bms-a").unwrap();
    let cost = bms.cost().unwrap();
    assert!(cost.flash_kb > 0);
    let budget = Budget::of(&bms, Some(BASE)).unwrap();
    assert_eq!(
        (budget.flash_kb, budget.heap_kb),
        (1_000 + cost.flash_kb, cost.heap_kb)
    );
}

#[test]
fn every_build_of_the_catalog_is_measured_and_the_full_one_fits() {
    let full = Budget::of(&Set::full(), BASE_COST).unwrap();
    assert!(full.fits(), "{full:?}");
    for feature in &CATALOG {
        assert!(Budget::of(&Set::parse(feature.id).unwrap(), BASE_COST).is_some());
    }
}

#[test]
fn a_budget_over_either_limit_does_not_fit() {
    let at = |flash_kb, heap_kb| Budget {
        flash_kb,
        flash_limit_kb: 100,
        heap_kb,
        heap_limit_kb: 50,
    };
    assert!(at(100, 50).fits());
    assert!(!at(101, 50).fits());
    assert!(!at(100, 51).fits());
}

#[test]
fn builds_with_another_sdkconfig_get_a_folder_of_their_own() {
    assert_eq!(Set::full().target_dir(), "target");
    assert_eq!(
        Set::parse("telegram,bms-jk").unwrap().target_dir(),
        "target"
    );
    assert_eq!(
        Set::parse("telegram,mqtt").unwrap().target_dir(),
        "target-no-bluetooth"
    );
}

#[test]
fn each_group_has_the_id_the_admin_page_keys_its_choice_by() {
    let ids: Vec<&str> = Group::ALL.iter().map(|g| g.id()).collect();
    assert_eq!(ids, ["bms", "inverter"]);
}
