use syn::visit_mut::{self, VisitMut};
use syn::{Block, ExprMatch, Item, Stmt};
use web_doctor_core::rust_rules::{is_test_only, is_test_only_expr};

use crate::model::{ProjectSnapshot, SourceFile};
use crate::rules::production::production_files;

pub(super) type ParsedFile<'p> = (&'p SourceFile, syn::File);

pub(super) fn parse_production_files(project: &ProjectSnapshot) -> Vec<ParsedFile<'_>> {
    production_files(project)
        .filter_map(|file| Some((file, syn::parse_file(&file.text).ok()?)))
        .filter(|(_, parsed)| !is_test_only(&parsed.attrs))
        .map(|(file, mut parsed)| {
            RemoveTestCode.visit_file_mut(&mut parsed);
            (file, parsed)
        })
        .collect()
}

struct RemoveTestCode;

impl VisitMut for RemoveTestCode {
    fn visit_block_mut(&mut self, block: &mut Block) {
        block.stmts.retain(|statement| !match statement {
            Stmt::Local(local) => is_test_only(&local.attrs),
            Stmt::Macro(statement) => is_test_only(&statement.attrs),
            Stmt::Expr(expr, _) => is_test_only_expr(expr),
            Stmt::Item(Item::Fn(function)) => is_test_only(&function.attrs),
            Stmt::Item(Item::Use(import)) => is_test_only(&import.attrs),
            Stmt::Item(_) => false,
        });
        visit_mut::visit_block_mut(self, block);
    }

    fn visit_expr_match_mut(&mut self, expr: &mut ExprMatch) {
        expr.arms.retain(|arm| !is_test_only(&arm.attrs));
        visit_mut::visit_expr_match_mut(self, expr);
    }
}
