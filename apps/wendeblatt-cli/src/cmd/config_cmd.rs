//! `config path`.

use serde_json::json;

use crate::output::Out;
use crate::paths::{CONFIG_ENV, Paths};

pub(crate) fn path(out: Out, paths: &Paths) {
    let show = |p: &std::path::Path| p.display().to_string();
    let human = format!(
        "config          {}\nsessions        {}\nlocks           {}\ntaxonomy cache  {}\nlogs            {}\n\n\
         Overrides: WENDEBLATT_HOME (store root), {CONFIG_ENV} (config file).",
        show(&paths.config),
        show(&paths.sessions),
        show(&paths.locks),
        show(&paths.taxonomy_cache),
        show(&paths.logs),
    );
    out.success(
        json!({
            "config": show(&paths.config),
            "sessions": show(&paths.sessions),
            "locks": show(&paths.locks),
            "taxonomy_cache": show(&paths.taxonomy_cache),
            "logs": show(&paths.logs),
        }),
        &human,
    );
}
