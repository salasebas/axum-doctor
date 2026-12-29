pub struct Router;

impl Router {
    pub fn new() -> Self {
        Self
    }

    pub fn route<T>(self, _path: &str, _handler: T) -> Self {
        self
    }
}

pub mod routing {
    pub fn get<T>(handler: T) -> T {
        handler
    }
}
