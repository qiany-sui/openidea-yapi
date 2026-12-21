// Minimal Java source scanner: comment/string-aware, char-offset based.
//
// All internal offsets are *char* positions (not bytes) so Chinese comments
// never shift anything. Two views of one file:
//   code : comments blanked to spaces, strings intact  (extract string literals)
//   scan : comments AND string/char literal contents blanked (structural parsing)

#[derive(Debug, Clone)]
pub struct Comment {
    pub start: usize, // char offset of '/'
    pub end: usize,   // char offset just past the comment
    pub text: String, // raw text from the original source
    pub javadoc: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Javadoc {
    pub desc: String,
    /// @param name -> description
    pub params: Vec<(String, String)>,
    pub ret: String,
}

#[derive(Debug, Clone)]
pub struct Ann {
    pub name: String,
    /// Argument text between the parens (strings intact, comments gone). Empty when none.
    pub args: String,
}

#[derive(Debug, Clone)]
pub struct FieldRaw {
    pub name: String,
    pub java_type: String,
    pub anns: Vec<Ann>,
    pub javadoc: Option<Javadoc>,
    /// `static` fields are constants (e.g. serialVersionUID) and never part of a DTO payload.
    pub is_static: bool,
}

#[derive(Debug, Clone)]
pub struct MethodRaw {
    pub is_public: bool,
    pub is_static: bool,
    pub name: String,
    pub return_type: String,
    /// Full parameter list text (strings intact, comments gone).
    pub params_text: String,
    pub anns: Vec<Ann>,
    pub javadoc: Option<Javadoc>,
    pub leading_comment: Option<String>,
}

#[derive(Debug, Clone)]
pub struct EnumBody {
    pub constants: Vec<(String, Vec<Ann>)>,
    pub member_anns: Vec<Ann>,
}

#[derive(Debug, Clone)]
pub struct JavaClass {
    pub name: String,
    /// 包内的类型路径，保留外部类以区分同名成员类型。
    pub qualified_name: String,
    /// 原始类型声明，用于拒绝不支持的继承并解析泛型参数。
    pub declaration: String,
    pub incomplete: bool,
    /// "class" | "interface" | "enum" | "record"
    pub kind: String,
    pub enum_body: Option<EnumBody>,
    pub anns: Vec<Ann>,
    pub javadoc: Option<Javadoc>,
    pub fields: Vec<FieldRaw>,
    pub methods: Vec<MethodRaw>,
}

#[derive(Debug, Clone, Default)]
pub struct JavaFile {
    pub code: Vec<char>, // comments blanked
    pub scan: Vec<char>, // comments + string contents blanked
    pub comments: Vec<Comment>,
    pub classes: Vec<JavaClass>, // top-level and nested classes
}

impl JavaFile {
    pub fn parse(src: &str) -> JavaFile {
        let chars: Vec<char> = src.chars().collect();
        let mut f = JavaFile::default();

        // char idx -> byte offset, for slicing the original text
        let mut byte_of: Vec<usize> = Vec::with_capacity(chars.len() + 1);
        {
            let mut b = 0usize;
            for c in &chars {
                byte_of.push(b);
                b += c.len_utf8();
            }
            byte_of.push(b);
        }

        // ---- pass 1: comment/string scan, build `code` ----
        let mut code: Vec<char> = Vec::with_capacity(chars.len());
        let n = chars.len();
        let mut i = 0usize;
        let mut state = 0u8; // 0 normal, 3 string, 4 char, 5 text block
        while i < n {
            let c = chars[i];
            match state {
                0 => {
                    if c == '/' && i + 1 < n && chars[i + 1] == '/' {
                        let start = i;
                        while i < n && chars[i] != '\n' {
                            code.push(' ');
                            i += 1;
                        }
                        f.comments.push(Comment {
                            start,
                            end: i,
                            text: self_slice(&chars, &byte_of, start, i),
                            javadoc: false,
                        });
                    } else if c == '/' && i + 1 < n && chars[i + 1] == '*' {
                        let start = i;
                        let jd = i + 2 < n && chars[i + 2] == '*';
                        code.push(' ');
                        code.push(' ');
                        i += 2;
                        while i < n {
                            if chars[i] == '*' && i + 1 < n && chars[i + 1] == '/' {
                                code.push(' ');
                                code.push(' ');
                                i += 2;
                                break;
                            }
                            code.push(if chars[i] == '\n' { '\n' } else { ' ' });
                            i += 1;
                        }
                        f.comments.push(Comment {
                            start,
                            end: i,
                            text: self_slice(&chars, &byte_of, start, i),
                            javadoc: jd,
                        });
                    } else if c == '"' && i + 2 < n && chars[i + 1] == '"' && chars[i + 2] == '"' {
                        code.push('"');
                        code.push('"');
                        code.push('"');
                        i += 3;
                        state = 5;
                    } else if c == '"' {
                        code.push('"');
                        i += 1;
                        state = 3;
                    } else if c == '\'' {
                        code.push('\'');
                        i += 1;
                        state = 4;
                    } else {
                        code.push(c);
                        i += 1;
                    }
                }
                3 => {
                    if c == '\\' && i + 1 < n {
                        code.push(c);
                        code.push(chars[i + 1]);
                        i += 2;
                    } else if c == '"' {
                        code.push('"');
                        i += 1;
                        state = 0;
                    } else {
                        code.push(c);
                        i += 1;
                    }
                }
                4 => {
                    if c == '\\' && i + 1 < n {
                        code.push(c);
                        code.push(chars[i + 1]);
                        i += 2;
                    } else if c == '\'' {
                        code.push('\'');
                        i += 1;
                        state = 0;
                    } else {
                        code.push(c);
                        i += 1;
                    }
                }
                _ => {
                    // text block
                    if c == '"' && i + 2 < n && chars[i + 1] == '"' && chars[i + 2] == '"' {
                        code.push('"');
                        code.push('"');
                        code.push('"');
                        i += 3;
                        state = 0;
                    } else if c == '\\' && i + 1 < n {
                        code.push(c);
                        code.push(chars[i + 1]);
                        i += 2;
                    } else {
                        code.push(c);
                        i += 1;
                    }
                }
            }
        }

        // ---- pass 2: blank string/char contents for `scan` ----
        let mut scan: Vec<char> = Vec::with_capacity(code.len());
        {
            let mut i = 0usize;
            let mut state = 0u8;
            while i < code.len() {
                let c = code[i];
                match state {
                    0 => {
                        if c == '"'
                            && i + 2 < code.len()
                            && code[i + 1] == '"'
                            && code[i + 2] == '"'
                        {
                            scan.push('"');
                            scan.push('"');
                            scan.push('"');
                            i += 3;
                            state = 5;
                        } else if c == '"' {
                            scan.push('"');
                            i += 1;
                            state = 3;
                        } else if c == '\'' {
                            scan.push('\'');
                            i += 1;
                            state = 4;
                        } else {
                            scan.push(c);
                            i += 1;
                        }
                    }
                    3 | 4 => {
                        if c == '\\' && i + 1 < code.len() {
                            scan.push(' ');
                            scan.push(' ');
                            i += 2;
                        } else if (state == 3 && c == '"') || (state == 4 && c == '\'') {
                            scan.push(c);
                            i += 1;
                            state = 0;
                        } else {
                            scan.push(' ');
                            i += 1;
                        }
                    }
                    _ => {
                        if c == '"'
                            && i + 2 < code.len()
                            && code[i + 1] == '"'
                            && code[i + 2] == '"'
                        {
                            scan.push('"');
                            scan.push('"');
                            scan.push('"');
                            i += 3;
                            state = 0;
                        } else if c == '\\' && i + 1 < code.len() {
                            scan.push(' ');
                            scan.push(' ');
                            i += 2;
                        } else {
                            scan.push(' ');
                            i += 1;
                        }
                    }
                }
            }
        }

        f.code = code;
        f.scan = scan;
        f.parse_classes();
        f
    }

    fn parse_classes(&mut self) {
        let s = self.scan.clone();
        let n = s.len();
        let mut i = 0usize;
        while i < n {
            if starts_word(&s, i, "class")
                || starts_word(&s, i, "interface")
                || starts_word(&s, i, "enum")
                || starts_word(&s, i, "record")
            {
                // must follow whitespace / block boundary — excludes `Foo.class`
                let ok_left = i == 0
                    || s[i - 1].is_whitespace()
                    || matches!(s[i - 1], '{' | '}' | ';' | ')' | ',');
                if ok_left && let Some(end) = self.parse_one_class(i, &s, "") {
                    i = end;
                    continue;
                }
            }
            i += 1;
        }
    }

    /// Parses the class whose `class`/`interface`/`enum`/`record` keyword starts at `kw`.
    /// `s` is the current scan view. Returns the char offset just past the class body.
    fn parse_one_class(&mut self, kw: usize, s: &[char], enclosing: &str) -> Option<usize> {
        let code = self.code.clone();
        let n = s.len();
        let kind = {
            if starts_word(s, kw, "interface") {
                "interface"
            } else if starts_word(s, kw, "enum") {
                "enum"
            } else if starts_word(s, kw, "record") {
                "record"
            } else {
                "class"
            }
        };

        // find first '{' outside parens (records have a header param list)
        let mut i = kw;
        let mut paren = 0i32;
        while i < n {
            match s[i] {
                '(' => paren += 1,
                ')' => paren -= 1,
                '{' if paren == 0 => break,
                ';' if paren == 0 => return Some(i), // e.g. `class A;` weirdness
                _ => {}
            }
            i += 1;
        }
        if i >= n {
            return Some(i);
        }
        let body_open = i;
        let body_close = match_forward(s, body_open, '{', '}')?;

        // Class name = first identifier right after the keyword. Never scan
        // backwards: `class Foo extends Model<Foo>` would yield `Model`.
        let name = {
            let mut k = kw;
            while k < body_open && is_id(s[k]) {
                k += 1; // skip the keyword itself
            }
            while k < body_open && !is_id(s[k]) {
                k += 1; // skip whitespace
            }
            let start = k;
            while k < body_open && is_id(s[k]) {
                k += 1;
            }
            s[start..k].iter().collect::<String>()
        };
        if name.is_empty() {
            return Some(body_close + 1);
        }

        let anns = collect_annotations(s, &code, kw);
        let javadoc = self.javadoc_before(kw);

        let qualified_name = if enclosing.is_empty() {
            name.clone()
        } else {
            format!("{enclosing}.{name}")
        };
        let mut cls = JavaClass {
            qualified_name,
            name,
            declaration: code[kw..body_open].iter().collect(),
            incomplete: false,
            kind: kind.to_string(),
            enum_body: None,
            anns,
            javadoc,
            fields: Vec::new(),
            methods: Vec::new(),
        };

        if kind == "record" {
            if let Some(open) = (kw..body_open).find(|&i| s[i] == '(') {
                if let Some(close) = match_forward(s, open, '(', ')') {
                    let components: String = code[open + 1..close].iter().collect();
                    for component in split_args(&components) {
                        let plain = strip_annotations(&component);
                        if let Some((ty, name)) = plain.trim().rsplit_once(char::is_whitespace) {
                            let chars: Vec<_> = component.chars().collect();
                            cls.fields.push(FieldRaw {
                                name: name.into(),
                                java_type: ty.trim().into(),
                                anns: collect_annotations_range(&chars, &chars, 0, chars.len()),
                                javadoc: cls
                                    .javadoc
                                    .as_ref()
                                    .and_then(|jd| jd.params.iter().find(|(n, _)| n == name))
                                    .map(|(_, desc)| Javadoc {
                                        desc: desc.clone(),
                                        ..Default::default()
                                    }),
                                is_static: false,
                            });
                        } else {
                            cls.incomplete = true;
                        }
                    }
                } else {
                    cls.incomplete = true;
                }
            } else {
                cls.incomplete = true;
            }
        }

        // Walk the class body.
        let mut j = body_open + 1;
        if kind == "enum" {
            // 分号前是常量列表，不能把带参数的常量当作方法或多字段声明。
            if let Some((body, next)) = self.parse_enum_constants(j, body_close) {
                cls.enum_body = Some(body);
                j = next;
            } else {
                cls.incomplete = true;
                j = body_close;
            }
        }
        let mut stmt_start = j;
        let mut depth = 0i32;
        let mut paren = 0i32;
        while j < body_close {
            let c = s[j];
            match c {
                '{' => {
                    if depth == 0 && paren == 0 {
                        let header: String = s[stmt_start..j].iter().collect();
                        let header_t = header.trim();
                        let has_paren = header_t.contains('(');
                        // An '=' before the first '(' marks a field initializer or
                        // lambda (`int[] a = {...}`, `Runnable r = () -> {...}`);
                        // an '=' after it is an annotation argument
                        // (`@RequestParam(defaultValue = "1")`) and the header is
                        // still a method.
                        let init_before_paren = match (header_t.find('='), header_t.find('(')) {
                            (Some(eq), Some(paren)) => eq < paren,
                            (Some(_), None) => true,
                            _ => false,
                        };
                        if !init_before_paren
                            && let Some(kw_off) = self.find_type_keyword(stmt_start, j)
                        {
                            // nested type (annotations may precede)
                            if let Some(end) = self.parse_one_class(kw_off, s, &cls.qualified_name)
                            {
                                j = end;
                                stmt_start = j;
                                continue;
                            }
                        } else if let Some(body) = &mut cls.enum_body {
                            body.member_anns
                                .extend(collect_annotations_range(s, &code, stmt_start, j));
                            j = match_forward(s, j, '{', '}')? + 1;
                            stmt_start = j;
                            continue;
                        } else if has_paren && !init_before_paren {
                            // method
                            if let Some(m) = self.parse_method(stmt_start, j, s, &code) {
                                cls.methods.push(m);
                            }
                            let close = match_forward(s, j, '{', '}')?;
                            j = close + 1;
                            stmt_start = j;
                            continue;
                        } else {
                            // initializer block / array literal / lambda field — skip the block
                            if header_t.contains('=')
                                && !header_t.split_whitespace().any(|w| w == "static")
                            {
                                cls.incomplete = true;
                            }
                            let close = match_forward(s, j, '{', '}')?;
                            j = close + 1;
                            stmt_start = j;
                            continue;
                        }
                    }
                    depth += 1;
                    j += 1;
                }
                '}' => {
                    depth -= 1;
                    j += 1;
                }
                ';' => {
                    if depth == 0 && paren == 0 {
                        if let Some(body) = &mut cls.enum_body {
                            // 字段和抽象方法不参与枚举取值，只检查会改变 JSON 表示的注解。
                            body.member_anns
                                .extend(collect_annotations_range(s, &code, stmt_start, j));
                        } else {
                            self.parse_field(stmt_start, j, s, &code, &mut cls);
                        }
                        j += 1;
                        stmt_start = j;
                        continue;
                    }
                    j += 1;
                }
                '(' => {
                    paren += 1;
                    j += 1;
                }
                ')' => {
                    paren -= 1;
                    j += 1;
                }
                _ => j += 1,
            }
        }
        self.classes.push(cls);
        Some(body_close + 1)
    }

    fn parse_enum_constants(&self, start: usize, end: usize) -> Option<(EnumBody, usize)> {
        let s = &self.scan[..end];
        let mut body = EnumBody {
            constants: Vec::new(),
            member_anns: Vec::new(),
        };
        let mut i = skip_space(s, start);
        while i < end && s[i] != ';' {
            let mut anns = Vec::new();
            while s.get(i) == Some(&'@') {
                let (ann, next) = annotation_at(s, &self.code, i)?;
                anns.push(ann);
                i = skip_space(s, next);
            }
            let begin = i;
            if !is_id(*s.get(i)?) || s[i].is_ascii_digit() {
                return None;
            }
            while i < end && is_id(s[i]) {
                i += 1;
            }
            let name = s[begin..i].iter().collect();
            i = skip_space(s, i);
            if s.get(i) == Some(&'(') {
                i = skip_space(s, match_forward(s, i, '(', ')')? + 1);
            }
            if s.get(i) == Some(&'{') {
                let close = match_forward(s, i, '{', '}')?;
                // 常量实现中的方法注解不能当作常量自身的重命名。
                body.member_anns
                    .extend(collect_annotations_range(s, &self.code, i, close));
                i = skip_space(s, close + 1);
            }
            body.constants.push((name, anns));
            match s.get(i) {
                None | Some(';') => break,
                Some(',') => i = skip_space(s, i + 1),
                _ => return None,
            }
        }
        Some((body, if i < end { i + 1 } else { i }))
    }

    fn find_type_keyword(&self, stmt_start: usize, brace: usize) -> Option<usize> {
        let s = &self.scan;
        let mut parens = 0;
        for i in stmt_start..brace {
            match s[i] {
                '(' => {
                    parens += 1;
                    continue;
                }
                ')' => {
                    parens -= 1;
                    continue;
                }
                _ => {}
            }
            if parens != 0 {
                continue;
            }
            for w in ["class", "interface", "enum", "record"] {
                if starts_word(s, i, w)
                    && s.get(i + w.len()).is_some_and(|c| c.is_whitespace())
                    && s[i + w.len()..brace]
                        .iter()
                        .find(|c| !c.is_whitespace())
                        .is_some_and(|c| is_id(*c))
                    && (i == 0
                        || s[i - 1].is_whitespace()
                        || matches!(s[i - 1], '{' | '}' | ';' | ')' | ','))
                {
                    return Some(i);
                }
            }
        }
        None
    }

    /// Parses a field statement ending at `semi` (exclusive).
    fn parse_field(
        &self,
        stmt_start: usize,
        semi: usize,
        s: &[char],
        code: &[char],
        cls: &mut JavaClass,
    ) {
        let header = strip_annotations(&s[stmt_start..semi].iter().collect::<String>());
        let t = header.trim();
        if t.is_empty() {
            return;
        }
        if split_args(t).len() > 1 {
            cls.incomplete = true;
            return;
        }
        // take text before '=' if present
        let decl = match t.find('=') {
            Some(p) => t[..p].trim_end(),
            None => t,
        };
        if decl.contains('(') {
            cls.incomplete = true;
            return;
        }
        let name = match decl.rsplit(|c: char| !is_id_c(c)).next() {
            Some(w) if !w.is_empty() && w.chars().all(is_id_c) => w.to_string(),
            _ => {
                cls.incomplete = true;
                return;
            }
        };
        if is_keyword(&name) {
            return;
        }
        let before = decl[..decl.len() - name.len()].trim();
        // type must start with an identifier char (rejects garbage from skipped blocks)
        if before.is_empty() || !is_id_c(before.chars().next().unwrap()) {
            return;
        }
        let ty = before
            .split_whitespace()
            .filter(|w| {
                !matches!(
                    *w,
                    "public"
                        | "private"
                        | "protected"
                        | "static"
                        | "final"
                        | "transient"
                        | "volatile"
                        | "abstract"
                )
            })
            .collect::<Vec<_>>()
            .join(" ");
        if ty.is_empty() {
            return;
        }
        let anns = collect_annotations_range(s, code, stmt_start, semi);
        let javadoc = self.javadoc_in_span(stmt_start, semi);
        let is_static = decl[..decl.len() - name.len()]
            .split_whitespace()
            .any(|w| w == "static" || w == "transient");
        cls.fields.push(FieldRaw {
            name,
            java_type: ty,
            anns,
            javadoc,
            is_static,
        });
    }

    /// Parses a method whose header spans [header_start, brace) — `brace` is the body '{'.
    fn parse_method(
        &self,
        header_start: usize,
        brace: usize,
        s: &[char],
        code: &[char],
    ) -> Option<MethodRaw> {
        // locate the real parameter '(' skipping annotation blocks like @Foo("x")
        let mut open_off = None;
        let mut javadoc = None;
        let mut leading_comment = None;
        let mut anns = Vec::new();
        let mut leading = true;
        let mut i = header_start;
        while i < brace {
            let start = i;
            i = skip_space(s, i);
            if i >= brace {
                break;
            }
            // 只在声明开头和前置注解之间取注释，不能把注解实参或方法参数的说明当作标题。
            if leading && start < i {
                let first = self.comments.partition_point(|c| c.start < start);
                let last = self.comments.partition_point(|c| c.end <= i);
                let comments = &self.comments[first..last];
                if let Some(doc) = comments.iter().rev().find(|c| c.javadoc) {
                    javadoc = Some(&doc.text);
                } else if let Some(text) = self.leading_comment(comments, i) {
                    leading_comment = Some(text);
                }
            }
            if let Some((ann, next)) = annotation_at(&s[..brace], code, i) {
                anns.push(ann);
                i = next;
                continue;
            }
            leading = false;
            if s[i] == '(' {
                open_off = Some(i);
                break;
            }
            i += 1;
        }
        let open_off = open_off?;
        let close_off = match_forward(s, open_off, '(', ')')?;
        let params_text: String = code[open_off + 1..close_off].iter().collect();

        // name = identifier right before the '('
        let mut j = open_off;
        while j > header_start && s[j - 1].is_whitespace() {
            j -= 1;
        }
        let mut k = j;
        while k > header_start && is_id(s[k - 1]) {
            k -= 1;
        }
        let name: String = s[k..j].iter().collect();
        if name.is_empty() || is_keyword(&name) {
            return None;
        }

        // return type = tokens between header_start and the name, minus
        // annotation blocks (their args are blanked in the scan view) and modifiers
        let mut ret_toks: Vec<String> = Vec::new();
        let mut i = header_start;
        while i < k {
            while i < k && s[i].is_whitespace() {
                i += 1;
            }
            if i >= k {
                break;
            }
            if s[i] == '@' {
                i += 1;
                while i < k && (is_id(s[i]) || s[i] == '.') {
                    i += 1;
                }
                while i < k && s[i].is_whitespace() {
                    i += 1;
                }
                if i < k && s[i] == '(' {
                    i = match_forward(s, i, '(', ')')? + 1;
                }
                continue;
            }
            let start = i;
            while i < k && !s[i].is_whitespace() {
                i += 1;
            }
            ret_toks.push(s[start..i].iter().collect());
        }
        let ret = ret_toks
            .into_iter()
            .filter(|w| {
                !matches!(
                    w.as_str(),
                    "public"
                        | "private"
                        | "protected"
                        | "static"
                        | "final"
                        | "abstract"
                        | "synchronized"
                        | "native"
                        | "default"
                        | "strictfp"
                )
            })
            .collect::<Vec<_>>()
            .join(" ");
        let header: String = s[header_start..k].iter().collect();
        let mapped = anns.iter().any(|a| a.name.ends_with("Mapping"));
        let javadoc = javadoc.map(|text| parse_doc(text, mapped));
        Some(MethodRaw {
            is_public: header.split_whitespace().any(|w| w == "public"),
            is_static: header.split_whitespace().any(|w| w == "static"),
            name,
            return_type: ret,
            params_text,
            anns,
            javadoc,
            leading_comment,
        })
    }

    fn leading_comment(&self, comments: &[Comment], mut end: usize) -> Option<String> {
        let mut lines = Vec::new();
        for c in comments.iter().rev() {
            let gap = &self.scan[c.end..end];
            if gap.iter().filter(|&&ch| ch == '\n').count() > 1 {
                break;
            }
            // 排除上一字段、方法或注解同行的尾注。
            let previous = self.scan[..c.start]
                .iter()
                .rev()
                .find(|&&ch| ch == '\n' || !ch.is_whitespace());
            if !matches!(previous, None | Some('\n' | '{')) {
                break;
            }
            if let Some(line) = c.text.strip_prefix("//") {
                lines.push(line.trim());
                end = c.start;
            } else if lines.is_empty() {
                let text = c.text.strip_prefix("/*")?.strip_suffix("*/")?;
                return Some(parse_doc(text, true).desc);
            } else {
                break;
            }
        }
        lines.reverse();
        (!lines.is_empty()).then(|| lines.join("\n"))
    }

    /// Last javadoc comment before `pos` such that only whitespace/annotations sit between.
    fn javadoc_before(&self, pos: usize) -> Option<Javadoc> {
        self.javadoc_before_range(pos)
    }

    fn javadoc_before_range(&self, from: usize) -> Option<Javadoc> {
        let s = &self.scan;
        let mut best: Option<&Comment> = None;
        for c in &self.comments {
            if !c.javadoc || c.end > from {
                continue;
            }
            let between = &s[c.end..from];
            // `"` and `=` appear when annotations with (blanked) string args sit between
            if between.iter().all(|ch| {
                ch.is_whitespace()
                    || *ch == '@'
                    || *ch == '('
                    || *ch == ')'
                    || *ch == '"'
                    || *ch == '='
                    || *ch == '.'
                    || *ch == ','
                    || is_id(*ch)
            }) {
                best = Some(c);
            }
        }
        best.filter(|c| from - c.end < 400)
            .map(|c| parse_javadoc(&c.text))
    }

    /// Javadoc for a member whose declaration spans [a, b): the comment sits
    /// INSIDE the span (after stmt_start), followed by only annotations and
    /// the member signature up to b.
    fn javadoc_in_span(&self, a: usize, b: usize) -> Option<Javadoc> {
        let s = &self.scan;
        let mut best: Option<&Comment> = None;
        for c in &self.comments {
            if !c.javadoc || c.start < a || c.end > b {
                continue;
            }
            let between = &s[c.end..b];
            if between.iter().all(|ch| {
                ch.is_whitespace()
                    || matches!(
                        *ch,
                        '@' | '(' | ')' | '"' | '=' | ',' | ':' | '<' | '>' | '.'
                    )
                    || is_id(*ch)
            }) {
                best = Some(c);
            }
        }
        best.filter(|c| b - c.end < 600)
            .map(|c| parse_javadoc(&c.text))
    }
}

// ---------------------------------------------------------------------------
// free helpers
// ---------------------------------------------------------------------------

fn self_slice(chars: &[char], _byte_of: &[usize], a: usize, z: usize) -> String {
    chars[a..z].iter().collect()
}

pub fn is_id(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '$'
}

/// Remove annotation tokens `@Name` / `@Name(...)` (balanced) from a declaration header.
pub fn strip_annotations(t: &str) -> String {
    let c: Vec<char> = t.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < c.len() {
        if c[i] == '@' {
            i += 1;
            while i < c.len() && (is_id(c[i]) || c[i] == '.') {
                i += 1;
            }
            while i < c.len() && c[i].is_whitespace() {
                i += 1;
            }
            if i < c.len() && c[i] == '(' {
                let mut depth = 0i32;
                while i < c.len() {
                    if c[i] == '(' {
                        depth += 1;
                    } else if c[i] == ')' {
                        depth -= 1;
                        if depth == 0 {
                            i += 1;
                            break;
                        }
                    }
                    i += 1;
                }
            }
            out.push(' ');
        } else {
            out.push(c[i]);
            i += 1;
        }
    }
    out
}
pub fn is_id_c(c: char) -> bool {
    is_id(c)
}

pub fn starts_word(s: &[char], i: usize, w: &str) -> bool {
    let wc: Vec<char> = w.chars().collect();
    if i + wc.len() > s.len() {
        return false;
    }
    s[i..i + wc.len()] == wc[..] && (i + wc.len() >= s.len() || !is_id(s[i + wc.len()]))
}

/// Index of the matching close for the opener at `at` (1 level).
pub fn match_forward(s: &[char], at: usize, open: char, close: char) -> Option<usize> {
    let mut depth = 0i32;
    let mut i = at;
    while i < s.len() {
        if s[i] == open {
            depth += 1;
        } else if s[i] == close {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

/// Annotations on the declaration immediately preceding `pos`.
pub fn collect_annotations(s: &[char], code: &[char], pos: usize) -> Vec<Ann> {
    let mut start = pos;
    let mut paren = 0;
    while start > 0 {
        match s[start - 1] {
            ')' => paren += 1,
            '(' => paren -= 1,
            // 注解参数可含数组的大括号；只有括号外的分隔符才是上一条声明的边界。
            ';' | '{' | '}' if paren == 0 => break,
            _ => {}
        }
        start -= 1;
    }
    collect_annotations_range(s, code, start, pos)
}

fn skip_space(s: &[char], mut i: usize) -> usize {
    while i < s.len() && s[i].is_whitespace() {
        i += 1;
    }
    i
}

fn annotation_at(s: &[char], code: &[char], i: usize) -> Option<(Ann, usize)> {
    if s.get(i) != Some(&'@') || !is_id(*s.get(i + 1)?) {
        return None;
    }
    let mut j = i + 1;
    while j < s.len() && (is_id(s[j]) || s[j] == '.') {
        j += 1;
    }
    let qualified: String = s[i + 1..j].iter().collect();
    let name = qualified.rsplit('.').next()?.to_owned();
    let k = skip_space(s, j);
    let args = if s.get(k) == Some(&'(') {
        let close = match_forward(s, k, '(', ')')?;
        j = close + 1;
        code[k + 1..close].iter().collect()
    } else {
        String::new()
    };
    Some((Ann { name, args }, j))
}

/// All `@Name(...)`/`@Name` annotations contained in [a, b).
pub fn collect_annotations_range(s: &[char], code: &[char], a: usize, b: usize) -> Vec<Ann> {
    let mut anns = Vec::new();
    let mut i = a;
    while i < b {
        if let Some((ann, next)) = annotation_at(&s[..b], code, i) {
            anns.push(ann);
            i = next;
        } else {
            i += 1;
        }
    }
    anns
}

pub fn is_keyword(w: &str) -> bool {
    matches!(
        w,
        "if" | "else"
            | "for"
            | "while"
            | "switch"
            | "return"
            | "new"
            | "catch"
            | "do"
            | "try"
            | "throw"
            | "this"
            | "super"
    )
}

/// Parses a `/** ... */` comment into description / @param / @return.
pub fn parse_javadoc(text: &str) -> Javadoc {
    parse_doc(text, false)
}

fn parse_doc(text: &str, method: bool) -> Javadoc {
    let mut body = String::new();
    for line in text.lines() {
        let mut l = line.trim();
        if let Some(r) = l.strip_prefix("/**") {
            l = r;
        }
        if let Some(r) = l.strip_suffix("*/") {
            l = r;
        }
        let l = l.trim_start_matches('*').trim();
        body.push_str(l);
        body.push('\n');
    }
    let mut jd = Javadoc::default();
    let mut cur_tag: Option<String> = None;
    for line in body.lines() {
        let mut l = line.trim();
        if method && let Some(tag) = l.strip_prefix('@') {
            let name = tag.split([' ', '\t', ':', '：']).next().unwrap_or("");
            if name.eq_ignore_ascii_case("description") {
                l = tag[name.len()..].trim_start_matches([' ', '\t', ':', '：']);
                cur_tag = None;
            }
        }
        if let Some(rest) = l.strip_prefix('@') {
            let mut parts = rest.splitn(2, char::is_whitespace);
            let tag = parts.next().unwrap_or("").to_string();
            let rest = parts.next().unwrap_or("").trim().to_string();
            match tag.as_str() {
                "param" => {
                    let mut it = rest.splitn(2, char::is_whitespace);
                    let pname = it.next().unwrap_or("").to_string();
                    let d = it.next().unwrap_or("").to_string();
                    jd.params.push((pname, d));
                    cur_tag = Some("param".into());
                }
                "return" | "returns" => {
                    jd.ret = rest;
                    cur_tag = Some("return".into());
                }
                _ => cur_tag = None,
            }
        } else if !l.is_empty() {
            match cur_tag.as_deref() {
                None => {
                    if !jd.desc.is_empty() {
                        jd.desc.push(if method { '\n' } else { ' ' });
                    }
                    jd.desc.push_str(l);
                }
                Some("param") => {
                    if let Some(last) = jd.params.last_mut() {
                        last.1.push(' ');
                        last.1.push_str(l);
                    }
                }
                Some("return") => {
                    jd.ret.push(' ');
                    jd.ret.push_str(l);
                }
                _ => {}
            }
        }
    }
    jd
}

// ---------------------------------------------------------------------------
// string literal extraction from `code` (strings intact, comments blanked)
// ---------------------------------------------------------------------------

/// First quoted string literal in `text`, unescaped.
pub fn first_string(text: &str) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] == '"' {
            let mut out = String::new();
            let mut j = i + 1;
            while j < chars.len() {
                match chars[j] {
                    '\\' => {
                        if j + 1 < chars.len() {
                            out.push(chars[j + 1]);
                            j += 2;
                        } else {
                            j += 1;
                        }
                    }
                    '"' => return Some(out),
                    c => {
                        out.push(c);
                        j += 1;
                    }
                }
            }
            return None;
        }
        i += 1;
    }
    None
}

/// Splits annotation arguments on top-level commas. Commas inside strings,
/// `(...)`, `{...}`, `<...>` and `[...]` do not split.
pub fn split_args(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let (mut paren, mut brace, mut angle, mut bracket) = (0i32, 0i32, 0i32, 0i32);
    let mut in_str = false;
    let mut escaped = false;
    for c in text.chars() {
        if in_str {
            cur.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_str = false;
            }
            continue;
        }
        match c {
            '"' => {
                in_str = true;
                cur.push(c);
            }
            '(' => {
                paren += 1;
                cur.push(c);
            }
            ')' => {
                paren -= 1;
                cur.push(c);
            }
            '{' => {
                brace += 1;
                cur.push(c);
            }
            '}' => {
                brace -= 1;
                cur.push(c);
            }
            '<' => {
                angle += 1;
                cur.push(c);
            }
            '>' => {
                angle -= 1;
                cur.push(c);
            }
            '[' => {
                bracket += 1;
                cur.push(c);
            }
            ']' => {
                bracket -= 1;
                cur.push(c);
            }
            ',' if paren == 0 && brace == 0 && angle == 0 && bracket == 0 => {
                out.push(cur.trim().to_string());
                cur.clear();
            }
            _ => cur.push(c),
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    out
}

/// Raw source text of `attr = <value>` in an annotation's argument list, cut
/// at the next top-level comma. Quotes and braces are preserved, so enum
/// constants such as `RequestMethod.POST` can be read back verbatim.
pub fn ann_attr_raw(ann: &Ann, attr: &str) -> Option<String> {
    for seg in split_args(&ann.args) {
        if let Some(rest) = seg.strip_prefix(attr) {
            let rest = rest.trim_start();
            if let Some(v) = rest.strip_prefix('=') {
                return Some(v.trim().to_string());
            }
        }
    }
    None
}

/// Annotation attribute's string value: `attr = "v"` or `attr = { "a", "b" }`.
pub fn ann_string(ann: &Ann, attr: &str) -> Option<String> {
    let raw = ann_attr_raw(ann, attr)?;
    let raw = raw.trim_start();
    let raw = raw.strip_prefix('{').map(str::trim_start).unwrap_or(raw);
    first_string(raw)
}

/// Path value of a mapping annotation: `path =`/`value =` or the bare first string.
pub fn ann_path(ann: &Ann) -> Option<String> {
    ann_string(ann, "path")
        .or_else(|| ann_string(ann, "value"))
        .or_else(|| first_string(&ann.args))
}
