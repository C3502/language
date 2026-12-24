//! Native codegen stdlib submodule.

use super::*;

impl<'a> Codegen<'a> {
    pub(in crate::emit) fn emit_std_array_slice(
        &mut self,
        arr_word: &str,
        start_word: &str,
        end_word: &str,
    ) -> String {
        let arr_ptr = self.inttoptr(arr_word);
        let len = self.load_i64(&arr_ptr);
        let neg_s = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{neg_s} = icmp slt i64 {start_word}, 0"));
        let adj_s = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{adj_s} = add i64 {len}, {start_word}"));
        let s1 = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{s1} = select i1 {neg_s}, i64 {adj_s}, i64 {start_word}"
        ));
        let s_lt0 = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{s_lt0} = icmp slt i64 {s1}, 0"));
        let s2 = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{s2} = select i1 {s_lt0}, i64 0, i64 {s1}"));
        let s_gt = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{s_gt} = icmp sgt i64 {s2}, {len}"));
        let s3 = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{s3} = select i1 {s_gt}, i64 {len}, i64 {s2}"));
        let neg_e = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{neg_e} = icmp slt i64 {end_word}, 0"));
        let adj_e = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{adj_e} = add i64 {len}, {end_word}"));
        let e1 = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{e1} = select i1 {neg_e}, i64 {adj_e}, i64 {end_word}"
        ));
        let e_lt0 = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{e_lt0} = icmp slt i64 {e1}, 0"));
        let e2 = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{e2} = select i1 {e_lt0}, i64 0, i64 {e1}"));
        let e_gt = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{e_gt} = icmp sgt i64 {e2}, {len}"));
        let e3 = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{e3} = select i1 {e_gt}, i64 {len}, i64 {e2}"));
        let less = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{less} = icmp slt i64 {e3}, {s3}"));
        let diff = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{diff} = sub i64 {e3}, {s3}"));
        let count = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{count} = select i1 {less}, i64 0, i64 {diff}"));
        let res_ptr = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{res_ptr} = call ptr @tsp_array_slice(ptr {arr_ptr}, i64 {s3}, i64 {count})"
        ));
        self.ptrtoint(&res_ptr)
    }
}
