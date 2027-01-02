mod r#shared;

#[cfg(test)]
mod fixtures {
    fn debug() { dbg!(1); }
}

fn debug() { dbg!(1); }

#[path = "../src/tests"]
mod api {
    #[path = "requests.rs"]
    mod client;
}

#[path = "shared.rs"]
mod alias;

#[cfg(test)]
mod test_helpers;
