# Agent 开发中的语言边界与写法

本页记录写 Agent 代码时反复遇到的 ae 语言边界，以及经过验证的写法。每条都给出会报错的写法和可运行的替代写法。

## 字符串拼接会消耗操作数

```ae
let name = "note";
let path = root + "/" + name;
print(name);              // 报错：cannot use 'name' because it was moved
```

拼接按 move 处理，右侧字符串在表达式后失效。需要在多处使用时先复制：

```ae
let name = "note";
let name_copy = slice(name, 0, len(name));
let path = root + "/" + name_copy;
print(name);
```

`slice(s, 0, len(s))` 产生一个独立的 `string` 副本，是这类代码的常用写法。

## `push` 会移入元素

```ae
let result = dispatch(...);
push(results, result);
print(result);              // 报错：use of moved place
```

`push` 把元素移入容器。需要继续使用同一值时，先完成其他调用，再 `push`；或者 `push(results, slice(result, 0, len(result)))` 显式复制。

## `to_string` 不接受 `bool`

```ae
print(to_string(true));   // 报错：to_string expects an i64, f64, string or string view
```

用一个本地函数：

```ae
fn bool_text(value: bool) -> string {
    if value { return "true"; }
    return "false";
}
```

## `if` 不能作为表达式

```ae
let scheme = if secure { "https" } else { "http" };   // 报错：expected expression
```

先声明变量再赋值：

```ae
var scheme = "http";
if secure { scheme = "https"; }
```

## 传 `&string` 参数时不要加 `&`

```ae
var registry = build_registry(&workspace, approved);   // 报错：a borrow expression must be cast to a pointer
```

函数声明为 `fn build_registry(root: &string, ...)` 时，直接传变量名：

```ae
var registry = build_registry(workspace, approved);
```

`&` 只用于显式创建指针或 reborrow 的场景。

## 视图绑定不能声明为可变

```ae
fn join_base(base_path: &string) -> string {
    var base = base_path;     // 报错：a view binding cannot be mutable; declare it with 'let'
}
```

先复制再修改：

```ae
fn join_base(base_path: &string) -> string {
    var base = slice(base_path, 0, len(base_path));
    if ends_with(base, "/") { base = slice(base, 0, len(base) - 1); }
    return base;
}
```

## `pool_spawn` 的闭包不能捕获外部字符串

```ae
let root = ".ae-lab";
pool_spawn(workers, || -> i64 {
    write_text(child(root, "out.txt"), "x");   // 报错：borrow captures are not allowed
});
```

`pool_spawn` 把捕获值移入任务，字符串以借用方式出现在调用参数里会被拒绝。把路径在闭包内部用字面量与捕获的 `i64` 拼出来：

```ae
let index = 3;
pool_spawn(workers, || -> i64 {
    let path = ".ae-lab/out" + to_string(index) + ".txt";
    write_text(path, "x");
    return 1;
});
```

## 包外运行需要 `AE_STD`

`use "std/std/provider.ae"` 先按当前文件目录解析，再回退到编译器内置的标准库。编译器从安装布局发现 `std/`；在仓库外用 `ae new` 创建包时，需要显式指定：

```powershell
$env:AE_STD = "D:/用户/trevv/桌面/ae/ae/std"
ae run
```

## 会话与消息列表不是同一份状态

`AgentMessageList` 只保存发给 Provider 的协议消息；`AgentSession` 保存审计与恢复记录。两者都要在工具回合后更新。只更新会话不会让模型看到工具结果，只更新消息列表则无法恢复会话。

## 工具 schema 的层级

`AgentTool::agent_tool_schema` 返回参数对象本身：

```json
{"type":"object","properties":{"path":{"type":"string"}},"required":["path"]}
```

`tool_args_validate` 会自动解包 OpenAI 的 `{"type":"function","function":{...}}` 与 MCP 的 `{"name":...,"inputSchema":{...}}` 两种包装；返回裸参数对象仍然更清晰，也避免下游工具按错误层级读取。
