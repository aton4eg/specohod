// to do
// add custom feature list
// add custom attr list
// push tests to main (include impls, generic traits and other stuff)
// unwraps
// attrs in cfg don't work ='(
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use clap::Parser;

use ra_ap_hir::{
    Adt, CfgExpr, CfgOptions, Crate, EditionedFileId, HasSource, Impl, Module, ModuleDef, Semantics,
};
use ra_ap_ide::{AnalysisHost, RootDatabase};
use ra_ap_load_cargo::{LoadCargoConfig, ProcMacroServerChoice, load_workspace};
use ra_ap_paths::Utf8PathBuf;
use ra_ap_project_model::{ProjectManifest, ProjectWorkspace};
use ra_ap_syntax::ast::{CfgPredicate, HasAttrs, HasName};
use ra_ap_syntax::{AstNode, ast};
use ra_ap_vfs::{AbsPathBuf, Vfs};
use rustc_hash::FxHashMap;
use serde::Serialize;

#[derive(Parser)]
struct Args {
    #[arg(short, long)]
    manifest: PathBuf,
}

#[derive(Debug, Serialize)]
struct ModuleFacts {
    module_path: String,
    file_path: PathBuf,
    public_structs: Vec<StructInfo>,
    public_unions: Vec<UnionInfo>,
    public_enums: Vec<EnumInfo>,
    public_traits: Vec<String>,
    public_functions: Vec<String>,
}

#[derive(Debug, Serialize)]
struct FileModuleDeps {
    dependency: HashMap<PathBuf, HashSet<Dependency>>,
}

#[derive(Debug, Serialize, Hash, Eq, PartialEq)]
struct Dependency {
    module_path: String,
    file_path: PathBuf,
    spec_path: PathBuf,
}

#[derive(Debug, Serialize, Clone)]
struct StructInfo {
    name: String,
    fields: String,
    methods: Vec<String>,
}

#[derive(Debug, Serialize, Clone)]
struct EnumVariant {
    name: String,
    fields: String,
}

#[derive(Debug, Serialize, Clone)]
struct EnumInfo {
    name: String,
    variants: Vec<EnumVariant>,
    methods: Vec<String>,
}

#[derive(Debug, Serialize, Clone)]
struct UnionInfo {
    name: String,
    fields: String,
    methods: Vec<String>,
}

fn main() {
    let args = Args::parse();
    let workspace_root = if args.manifest.is_file() {
        args.manifest.parent().unwrap().to_path_buf()
    } else {
        args.manifest.clone()
    };

    let (host, vfs, _workspace) = load_db(&args.manifest);
    let db: &RootDatabase = host.raw_database();

    // at hir level there are already expanded macro and cfg were applied to code.
    // at ast level there are cfg check for every node to check dependency for active only.

    ra_ap_hir::attach_db(db, || {
        let sema = Semantics::new(db);

        //this loop runs on every module so ast sholdnt go every child module. run only one module a time
        for krate in Crate::all(db) {
            if krate.origin(db).is_local() {
                let cfg_options = krate.cfg(db);
                let module = krate.root_module(db);
                let mut list_of_modules: HashMap<PathBuf, Vec<ModuleFacts>> = HashMap::new();
                let mut list_of_deps: FileModuleDeps = FileModuleDeps {
                    dependency: HashMap::new(),
                };

                //notify sema about new module
                sema.parse(get_file_path_for_module(db, &vfs, &module).unwrap().0);
                //go through
                traverse_hir(
                    db,
                    &sema,
                    &vfs,
                    workspace_root.clone(),
                    &module,
                    &mut list_of_modules,
                    &mut list_of_deps,
                    &cfg_options,
                );

                for (_, mf) in list_of_modules {
                    write_facts(&mf);
                }

                //one file can own multiple modules
                for (file_path, md) in list_of_deps.dependency {
                    write_deps(file_path, md);
                }
            }
        }
    });
}

fn traverse_hir(
    db: &RootDatabase,
    sema: &Semantics<'_, RootDatabase>,
    vfs: &Vfs,
    workspace_root: PathBuf,
    module: &Module,
    list_of_modules: &mut HashMap<PathBuf, Vec<ModuleFacts>>,
    list_of_deps: &mut FileModuleDeps,
    cfg_options: &CfgOptions,
) {
    let (_, file_path) = get_file_path_for_module(db, vfs, module).unwrap();

    //for now the heuristics commented out. code relies on cfg attr check 
    // if !file_path.components().all(|c| c.as_os_str() != "tests" && c.as_os_str() != "test"){
    //     return;
    // }

    let segments: Vec<String> = module
        .path_to_root(db)
        .into_iter()
        .rev() // go from root to current
        .filter_map(|m| m.name(db).map(|name| name.as_str().to_string()))
        .collect();

    //for now the heuristics commented out. code relies on cfg attr check 
    //if they all return true, then so does all(). If any of them return false, it returns false.

    // if !segments.clone().iter().all(|c| c.as_str() != "tests" && c.as_str() != "test"){
    //     return;
    // }

    //db.body(def);

    let crate_name = module
        .krate(db)
        .display_name(db)
        .unwrap()
        .crate_name()
        .as_str()
        .to_string();
    let module_path = if segments.is_empty() {
        crate_name.to_string()
    } else {
        format!("{}::{}", crate_name, segments.join("::"))
    };

    let mut facts = ModuleFacts {
        module_path: module_path,
        file_path: file_path.into(),
        public_structs: Vec::new(),
        public_unions: Vec::new(),
        public_enums: Vec::new(),
        public_traits: Vec::new(),
        public_functions: Vec::new(),
    };

    //scan all deps in current module 
    traverse_deps(
        db,
        sema,
        vfs,
        workspace_root.clone(),
        &module,
        list_of_deps,
        &module.definition_source(db).file_syntax(db),
        cfg_options,
    );

    //now go through declarations. they are build with built-in attr applied
    for def in module.declarations(db) {
        match def {
            ModuleDef::Module(m) => {
                //notify sema about another one module
                sema.parse(get_file_path_for_def(db, sema, vfs, def).unwrap().0);
                //traverse should go for inline modules only. 
                //mod blabla should be considered as a statement, not the link to another source
                traverse_hir(
                    db,
                    sema,
                    vfs,
                    workspace_root.clone(),
                    &m,
                    list_of_modules,
                    list_of_deps,
                    cfg_options,
                );
            }
            ModuleDef::Adt(adt) => {
                if let Some(node) = adt.source(db) {
                    if is_pub(&node.value) {
                        match adt {
                            Adt::Struct(s) => {
                                let ast_node = s.source(db).unwrap();
                                //soft list - can include blanket impls
                                let relevant_impls: Vec<Impl> =
                                    Impl::all_for_type(sema.db, s.ty(db));

                                if let Some(mut struct_info) =
                                    build_struct_definition_with_public_fields(&sema, &ast_node.value)
                                {
                                    for s_impl in relevant_impls {
                                        if let Some(ast_node) = s_impl.source(db) {
                                            expand_struct_definition_with_public_methods(
                                                &sema,
                                                &ast_node.value,
                                                &mut struct_info,
                                            );
                                        }
                                    }

                                    facts.public_structs.push(struct_info);
                                }
                            }
                            Adt::Union(u) => {
                                let ast_node = u.source(db).unwrap();
                                //soft list - can include blanket impls
                                let relevant_impls: Vec<Impl> =
                                    Impl::all_for_type(sema.db, u.ty(db));

                                if let Some(mut union_info) =
                                    build_union_definition_with_public_fields(&sema, &ast_node.value)
                                {
                                    for u_impl in relevant_impls {
                                        if let Some(ast_node) = u_impl.source(db) {
                                            expand_union_definition_with_public_methods(
                                                &sema,
                                                &ast_node.value,
                                                &mut union_info,
                                            );
                                        }
                                    }

                                    facts.public_unions.push(union_info);
                                }
                            }
                            Adt::Enum(e) => {
                                let ast_node = e.source(db).unwrap();
                                //soft list - can include blanket impls
                                let relevant_impls: Vec<Impl> =
                                    Impl::all_for_type(sema.db, e.ty(db));

                                if let Some(mut enum_info) =
                                    build_enum_definition_with_public_fields(&sema, &ast_node.value)
                                {
                                    for e_impl in relevant_impls {
                                        if let Some(ast_node) = e_impl.source(db) {
                                            expand_enum_definition_with_public_methods(
                                                &sema,
                                                &ast_node.value,
                                                &mut enum_info,
                                            );
                                        }
                                    }

                                    facts.public_enums.push(enum_info);
                                }
                            }
                        }
                    }
                }
            }
            ModuleDef::Trait(t) => {
                if let Some(node) = t.source(db) {
                    if is_pub(&node.value) {
                        let ast_node = t.source(db).unwrap();
                        facts.public_traits.push(ast_node.value.to_string());
                    }
                }
            }
            ModuleDef::Function(f) => {
                if let Some(node) = f.source(db) {
                    if is_pub(&node.value) {
                        let ast_node = f.source(db).unwrap();
                        facts
                            .public_functions
                            .push(get_function_signature(&ast_node.value));
                    }
                }
            }
            _ => {}
        }
    }

    //since traverse is restricted with the only module and source and its inline childs, 
    //list_of_modules get here total desctiption for module in current source with the push
    list_of_modules
        .entry(facts.file_path.clone())
        .or_insert(Vec::new())
        .push(facts);
}

fn traverse_deps(
    db: &RootDatabase,
    sema: &Semantics<RootDatabase>,
    vfs: &Vfs,
    workspace_root: PathBuf,
    module: &Module,
    list_of_deps: &mut FileModuleDeps,
    node: &ra_ap_syntax::SyntaxNode,
    cfg_options: &CfgOptions,
) {
    let (_, dependent_file_path) = get_file_path_for_module(db, vfs, module).unwrap();
    //filter out active cfgs

    if is_node_cfg_disabled(node, cfg_options) {
        return; 
    }

    // if let Ok(res) = is_cfg_enabled(node,cfg_options) && !res{
    //     return ;
    // }
    //cast to item to expand macro, skip "use" (later cast to path gets reference to definitions independent of "use")
    //also module should be processed to 
    if let Some(item) = ast::Item::cast(node.clone()) {
        match item {
            ast::Item::Use(_) => {
                return;
            }
            ast::Item::MacroCall(m) => {
                if let Some(macro_exp) = sema.expand_macro_call(&m) {
                    traverse_deps(
                        db,
                        sema,
                        vfs,
                        workspace_root.clone(),
                        module,
                        list_of_deps,
                        &macro_exp.file_syntax(db),
                        cfg_options,
                    );
                }
            }
            ast::Item::Module(m) => match m.item_list() {
                //skip inline module
                Some(_) => {
                    return;
                }
                //thats the item like "mod blabla" so add dependency to generate descriptions on module libraries
                None => {
                    if let Some(module) = ast::Module::cast(node.clone())
                        && let Some(dependency_module) = sema.to_module_def(&module)
                        && let Some((_, dependency_file_path)) =
                            get_file_path_for_module(db, vfs, &dependency_module)
                        && dependency_file_path.starts_with(workspace_root.clone())
                        && dependent_file_path != dependency_file_path
                    {
                        let dependency_mod_path = get_absolute_module_path(sema, dependency_module);
                        let spec_path = dependency_file_path.clone();
                        spec_path.with_added_extension("spec.md");
                        let _ = list_of_deps
                            .dependency
                            .entry(dependent_file_path.clone())
                            .or_insert(HashSet::new())
                            .insert(Dependency {
                                module_path: dependency_mod_path.clone(),
                                file_path: dependency_file_path.clone(),
                                spec_path: spec_path.clone(),
                            });
                        return;
                    }
                }
            },
            _ => {}
        }
    }

    //this is distinct cast to handle path properly
    if let Some(path) = ast::Path::cast(node.clone()) {
        if let Some(ra_ap_hir::PathResolution::Def(def)) = sema.resolve_path(&path) {
            // Get the definition file path
            if let Some((_,dependency_file_path)) = get_file_path_for_def(db,sema, vfs, def)     
                && dependency_file_path.starts_with(workspace_root.clone()) //inside the project
                && dependent_file_path != dependency_file_path           //node use external module
                && let Some(dependency_module) = def.module(db)
            // can identify module
            {
                let dependency_mod_path = get_absolute_module_path(sema, dependency_module);
                let spec_path = dependency_file_path.clone();
                spec_path.with_added_extension("spec.md");
                let _ = list_of_deps
                    .dependency
                    .entry(dependent_file_path)
                    .or_insert(HashSet::new())
                    .insert(Dependency {
                        module_path: dependency_mod_path.clone(),
                        file_path: dependency_file_path.clone(),
                        spec_path: spec_path.clone(),
                    });
                return;
            }
        }
    }

    //check childrens
    for child in node.children() {
        traverse_deps(
            db,
            sema,
            vfs,
            workspace_root.clone(),
            module,
            list_of_deps,
            &child,
            cfg_options,
        );
    }
}

fn load_db(manifest_path: &Path) -> (AnalysisHost, Vfs, ProjectWorkspace) {
    let utf8 = Utf8PathBuf::from(manifest_path.to_string_lossy().to_string());
    let abs = AbsPathBuf::assert(utf8);
    let manifest = ProjectManifest::discover_single(&abs).unwrap();
    let workspace = ProjectWorkspace::load(manifest, &Default::default(), &move |_| {}).unwrap();

    let config = LoadCargoConfig {
        load_out_dirs_from_check: true,
        with_proc_macro_server: ProcMacroServerChoice::Sysroot,
        prefill_caches: false,
        num_worker_threads: 4,
        proc_macro_processes: 4,
    };
    let extra_env = FxHashMap::default();
    let (db, vfs, _proc_macro) = load_workspace(workspace.clone(), &extra_env, &config).unwrap();
    let host = AnalysisHost::with_database(db);
    (host, vfs, workspace)
}

fn is_pub<N: ast::HasVisibility>(node: &N) -> bool {
    if let Some(vis) = node.visibility() {
        matches!(
            vis.kind(),
            ast::VisibilityKind::Pub
                | ast::VisibilityKind::PubCrate
                | ast::VisibilityKind::PubSuper
                | ast::VisibilityKind::In(_)
                | ast::VisibilityKind::PubSelf
        )
    } else {
        false
    }
}

fn write_facts(facts: &Vec<ModuleFacts>) {
    if let Some(first) = facts.first() {
        let json = serde_json::to_string_pretty(facts).unwrap();
        let _ = fs::write(first.file_path.clone().with_added_extension("facts.json"), json);
    }
}

fn write_deps(file_path: PathBuf, md: HashSet<Dependency>) {
    let json = serde_json::to_string_pretty(&md).unwrap();
    let _ = fs::write(file_path.with_added_extension("deps.json"), json);
}

fn build_struct_definition_with_public_fields(
    _sema: &Semantics<RootDatabase>,
    s: &ast::Struct,
) -> Option<StructInfo> {
    let mut public_struct_info = StructInfo {
        name: s.name()?.to_string(),
        fields: "".to_string(),
        methods: Vec::new(),
    };
    let mut public_fields = Vec::new();

    match s.field_list() {
        Some(ast::FieldList::RecordFieldList(field_list)) => {
            for field in field_list.fields() {
                if is_pub(&field) {
                    public_fields.push(field.syntax().text().to_string());
                }
            }
        }
        Some(ast::FieldList::TupleFieldList(field_list)) => {
            for field in field_list.fields() {
                if is_pub(&field) {
                    public_fields.push(field.syntax().text().to_string());
                }
            }
        }
        None => {}
    }
    public_struct_info.fields = public_fields.join(", ");
    Some(public_struct_info)

    //Some(format!("pub struct {}{}{{{}}};", name, generics, public_fields.join(", ")))
}

fn build_union_definition_with_public_fields(
    _sema: &Semantics<RootDatabase>,
    u: &ast::Union,
) -> Option<UnionInfo> {
    let mut public_union_info = UnionInfo {
        name: u.name()?.to_string(),
        fields: String::new(),
        methods: Vec::new(),
    };

    if let Some(record) = u.record_field_list() {
        let mut public_fields = Vec::new();

        for field in record.fields() {
            if is_pub(&field) {
                public_fields.push(field.syntax().text().to_string());
            }
        }
        public_union_info.fields = public_fields.join(", ");
    }

    Some(public_union_info)

    //Some(format!("pub struct {}{}{{{}}};", name, generics, public_fields.join(", ")))
}

fn build_enum_definition_with_public_fields(
    _sema: &Semantics<RootDatabase>,
    e: &ast::Enum,
) -> Option<EnumInfo> {
    let mut public_enum_info = EnumInfo {
        name: e.name()?.to_string(),
        variants: Vec::new(),
        methods: Vec::new(),
    };

    if let Some(vl) = e.variant_list() {
        for variant in vl.variants() {
            let mut public_fields = Vec::new();

            match variant.field_list() {
                Some(ast::FieldList::RecordFieldList(field_list)) => {
                    for field in field_list.fields() {
                        if is_pub(&field) {
                            public_fields.push(field.syntax().text().to_string());
                        }
                    }
                }
                Some(ast::FieldList::TupleFieldList(field_list)) => {
                    for field in field_list.fields() {
                        if is_pub(&field) {
                            public_fields.push(field.syntax().text().to_string());
                        }
                    }
                }
                None => {}
            }

            let name = if let Some(name) = variant.name() {
                name.text().as_str().to_string()
            } else {
                "".to_string()
            };
            public_enum_info.variants.push(EnumVariant {
                name: name,
                fields: public_fields.join(", "),
            });
        }
    }

    Some(public_enum_info)

    //Some(format!("pub struct {}{}{{{}}};", name, generics, public_fields.join(", ")))
}

fn get_file_path_for_module(
    db: &RootDatabase,
    vfs: &Vfs,
    module: &ra_ap_hir::Module,
) -> Option<(EditionedFileId, PathBuf)> {
    let mut m = module.clone();
    if m.is_inline(db) {
        while let Some(m_) = m.parent(db)
            && m.is_inline(db)
        {
            m = m_;
        }
    }

    let file_id = m.as_source_file_id(db)?;
    let file_path = vfs.file_path(file_id.file_id(db)).as_path()?;
    Some((file_id, file_path.into()))
}

fn get_file_path_for_def(
    db: &RootDatabase,
    sema: &Semantics<RootDatabase>,
    vfs: &Vfs,
    def: ModuleDef,
) -> Option<(EditionedFileId, PathBuf)> {
    let module = match def {
        ModuleDef::Module(m) => m,
        ModuleDef::Adt(adt) => adt.module(sema.db),
        ModuleDef::Trait(t) => t.module(sema.db),
        ModuleDef::Function(f) => f.module(sema.db),
        ModuleDef::Const(c) => c.module(sema.db),
        ModuleDef::Static(s) => s.module(sema.db),
        ModuleDef::TypeAlias(ta) => ta.module(sema.db),
        _ => return None,
    };
    get_file_path_for_module(db, vfs, &module)
}

//this function returns absolute module path and resolves "super" "crate"  and other pretty stuff to plain paths
fn get_absolute_module_path(sema: &Semantics<RootDatabase>, module: ra_ap_hir::Module) -> String {
    let db = sema.db;
    let mut segments = Vec::new();
    for m in module.path_to_root(db).into_iter().rev() {
        if let Some(name) = m.name(db) {
            segments.push(name.as_str().to_string());
        } else {
            segments.push(
                m.krate(db)
                    .display_name(db)
                    .unwrap()
                    .crate_name()
                    .to_string(),
            );
        }
    }
    if segments.is_empty() {
        "missing".to_string()
    } else {
        segments.join("::")
    }
}

fn get_function_signature(f: &ast::Fn) -> String {
    let mut parts = Vec::new();
    for child in f.syntax().children() {
        // Skip attributes, they are not part of signature
        if ast::Attr::can_cast(child.kind()) {
            continue;
        }
        // Stop when we reach the function body
        if ast::BlockExpr::can_cast(child.kind()) {
            break;
        }
        parts.push(child.text().to_string());
    }
    parts.join(" ")
}

fn expand_struct_definition_with_public_methods(
    _sema: &Semantics<RootDatabase>,
    i: &ast::Impl,
    s: &mut StructInfo,
) {
    s.methods.extend(get_public_methods_from_impl(i));
}

fn expand_union_definition_with_public_methods(
    _sema: &Semantics<RootDatabase>,
    i: &ast::Impl,
    u: &mut UnionInfo,
) {
    u.methods.extend(get_public_methods_from_impl(i));
}

fn expand_enum_definition_with_public_methods(
    _sema: &Semantics<RootDatabase>,
    i: &ast::Impl,
    e: &mut EnumInfo,
) {
    e.methods.extend(get_public_methods_from_impl(i));
}

fn get_public_methods_from_impl(i: &ast::Impl) -> Vec<String> {
    let Some(assoc_list) = i.assoc_item_list() else {
        return Vec::new();
    };

    let mut methods = Vec::new();
    for item in assoc_list.assoc_items() {
        let item = match item {
            ast::AssocItem::Fn(f) => f,
            _ => continue,
        };

        if is_pub(&item) {
            methods.push(get_function_signature(&item));
        }
    }

    methods

    //Some(format!("pub struct {}{}{{{}}};", name, generics, public_fields.join(", ")))
}

fn is_cfg_enabled(node: &ra_ap_syntax::SyntaxNode, cfg_options: &CfgOptions) -> Result<bool, ()> {
    cfg_options
        .check(&CfgExpr::parse_from_ast(
            CfgPredicate::cast(node.clone()).ok_or(())?,
        ))
        .ok_or(())
}


fn is_node_cfg_disabled(node: &ra_ap_syntax::SyntaxNode, cfg_options: &CfgOptions) -> bool {

    node.children()
        .filter_map(ast::Attr::cast).any(  |attr|  {

            let Some(meta) = attr.meta() else { return false };
            let Some(path) = meta.path() else { return false };
            // Отбираем только #[cfg(...)], игнорируя #[derive], #[allow], #[cfg_attr] и т.п.
            if path.to_string() != "cfg" {
                return false;
            }
            // CFG_PREDICATE лежит внутри ATTR (в META/TOKEN_TREE), а не на самом ATTR.
            let Some(cp) = attr.syntax().descendants().find_map(CfgPredicate::cast) else {
                return false;
            };
            let ce = CfgExpr::parse_from_ast(cp);
            matches!(cfg_options.check(&ce), Some(false))
    })
}