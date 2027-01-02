use syn::{Arm, Block, ExprMatch, Item, Stmt};
use web_doctor_core::rust_rules::{is_test_only, is_test_only_expr};

pub fn production_statements(block: &Block) -> impl Iterator<Item = &Stmt> {
    block
        .stmts
        .iter()
        .filter(|statement| !is_test_statement(statement))
}

pub fn production_arms(expr: &ExprMatch) -> impl Iterator<Item = &Arm> {
    expr.arms.iter().filter(|arm| !is_test_only(&arm.attrs))
}

pub fn is_test_statement(statement: &Stmt) -> bool {
    match statement {
        Stmt::Local(local) => is_test_only(&local.attrs),
        Stmt::Macro(statement) => is_test_only(&statement.attrs),
        Stmt::Expr(expr, _) => is_test_only_expr(expr),
        Stmt::Item(Item::Fn(function)) => is_test_only(&function.attrs),
        Stmt::Item(Item::Use(import)) => is_test_only(&import.attrs),
        Stmt::Item(_) => false,
    }
}

/// Implements the methods of a [`syn::visit::Visit`] that skip statements and arms behind `cfg(test)`.
#[macro_export]
macro_rules! visit_production_code {
    ($ast:lifetime) => {
        fn visit_stmt(&mut self, statement: &$ast syn::Stmt) {
            if !$crate::functions::is_test_statement(statement) {
                syn::visit::visit_stmt(self, statement);
            }
        }

        fn visit_arm(&mut self, arm: &$ast syn::Arm) {
            if !web_doctor_core::rust_rules::is_test_only(&arm.attrs) {
                syn::visit::visit_arm(self, arm);
            }
        }
    };
}
