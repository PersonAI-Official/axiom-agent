# 测试反模式

**在以下情况加载此参考：** 编写或修改测试、添加 mock、或想要向生产代码添加仅测试使用的方法时。

## 概述

测试必须验证真实行为，而非 mock 行为。Mock 是隔离的手段，不是被测试的东西。

**核心原则：** 测试代码做什么，而非 mock 做什么。

**遵循严格的 TDD 可以防止这些反模式。**

## 铁律

```
1. 绝不测试 mock 行为
2. 绝不向生产类添加仅测试使用的方法
3. 绝不在不理解依赖的情况下 mock
```

## 反模式 1：测试 Mock 行为

**违规：**
```typescript
// ❌ 差：测试 mock 是否存在
test('renders sidebar', () => {
  render(<Page />);
  expect(screen.getByTestId('sidebar-mock')).toBeInTheDocument();
});
```

**为什么错：**
- 你在验证 mock 有效，而非组件有效
- 测试在 mock 存在时通过，不存在时失败
- 对真实行为什么也没告诉你

**用户搭档的纠正：** "我们在测试 mock 的行为吗？"

**修复：**
```typescript
// ✅ 好：测试真实组件或不要 mock 它
test('renders sidebar', () => {
  render(<Page />);  // 不要 mock sidebar
  expect(screen.getByRole('navigation')).toBeInTheDocument();
});

// 或者如果 sidebar 必须被 mock 以隔离：
// 不要断言 mock——测试有 sidebar 存在时 Page 的行为
```

### 门控函数

```
在对任何 mock 元素断言之前：
  问："我在测试真实组件行为还是仅 mock 存在？"

  如果在测试 mock 存在：
    停下——删除断言或取消 mock 组件

  改为测试真实行为
```

## 反模式 2：生产中的仅测试方法

**违规：**
```typescript
// ❌ 差：destroy() 仅在测试中使用
class Session {
  async destroy() {  // 看起来像生产 API！
    await this._workspaceManager?.destroyWorkspace(this.id);
    // ... 清理
  }
}

// 在测试中
afterEach(() => session.destroy());
```

**为什么错：**
- 生产类被仅测试代码污染
- 如果在生产中意外调用则危险
- 违反 YAGNI 和关注点分离
- 混淆了对象生命周期和实体生命周期

**修复：**
```typescript
// ✅ 好：测试工具处理测试清理
// Session 没有 destroy()——它在生产中是无状态的

// 在 test-utils/ 中
export async function cleanupSession(session: Session) {
  const workspace = session.getWorkspaceInfo();
  if (workspace) {
    await workspaceManager.destroyWorkspace(workspace.id);
  }
}

// 在测试中
afterEach(() => cleanupSession(session));
```

### 门控函数

```
在向生产类添加任何方法之前：
  问："这只被测试使用吗？"

  如果是：
    停下——不要添加
    放到测试工具中

  问："此类拥有此资源的生命周期吗？"

  如果否：
    停下——此方法放错了类
```

## 反模式 3：不理解就 Mock

**违规：**
```typescript
// ❌ 差：Mock 破坏了测试逻辑
test('detects duplicate server', () => {
  // Mock 阻止了测试依赖的配置写入！
  vi.mock('ToolCatalog', () => ({
    discoverAndCacheTools: vi.fn().mockResolvedValue(undefined)
  }));

  await addServer(config);
  await addServer(config);  // 应该抛出——但不会！
});
```

**为什么错：**
- 被 mock 的方法有测试依赖的副作用（写入配置）
- "为了安全"过度 mock 破坏了实际行为
- 测试因错误原因通过或神秘失败

**修复：**
```typescript
// ✅ 好：在正确层级 Mock
test('detects duplicate server', () => {
  // Mock 慢的部分，保留测试需要的行为
  vi.mock('MCPServerManager'); // 仅 mock 慢的服务器启动

  await addServer(config);  // 配置已写入
  await addServer(config);  // 重复检测 ✓
});
```

### 门控函数

```
在 mock 任何方法之前：
  停下——先不要 mock

  1. 问："真实方法有什么副作用？"
  2. 问："此测试依赖这些副作用中的哪些？"
  3. 问："我完全理解此测试需要什么吗？"

  如果依赖副作用：
    在更低层级 mock（实际慢的/外部的操作）
    或使用保留必要行为的测试替身
    而非测试依赖的高层级方法

  如果不确定测试依赖什么：
    先用真实实现运行测试
    观察实际需要发生什么
    然后在正确层级添加最少 mock

  危险信号：
    - "我 mock 这个为了安全"
    - "这可能很慢，最好 mock 它"
    - 不理解依赖链就 mock
```

## 反模式 4：不完整的 Mock

**违规：**
```typescript
// ❌ 差：部分 mock——仅你认为需要的字段
const mockResponse = {
  status: 'success',
  data: { userId: '123', name: 'Alice' }
  // 缺失：下游代码使用的 metadata
};

// 之后：当代码访问 response.metadata.requestId 时崩溃
```

**为什么错：**
- **部分 mock 隐藏结构假设** - 你只 mock 了你知道的字段
- **下游代码可能依赖你没包含的字段** - 静默失败
- **测试通过但集成失败** - Mock 不完整，真实 API 完整
- **虚假信心** - 测试对真实行为什么也没证明

**铁律：** Mock 完整的数据结构，如同它在现实中的样子，而非仅你的即时测试使用的字段。

**修复：**
```typescript
// ✅ 好：镜像真实 API 完整性
const mockResponse = {
  status: 'success',
  data: { userId: '123', name: 'Alice' },
  metadata: { requestId: 'req-789', timestamp: 1234567890 }
  // 真实 API 返回的所有字段
};
```

### 门控函数

```
在创建 mock 响应之前：
  检查："真实 API 响应包含哪些字段？"

  操作：
    1. 检查文档/示例中的实际 API 响应
    2. 包含系统下游可能消费的所有字段
    3. 验证 mock 完全匹配真实响应 schema

  关键：
    如果你在创建 mock，你必须理解完整结构
    部分 mock 在代码依赖被省略字段时静默失败

  如果不确定：包含所有文档化的字段
```

## 反模式 5：集成测试是事后想法

**违规：**
```
✅ 实现完成
❌ 没写测试
"准备好进行测试了"
```

**为什么错：**
- 测试是实现的一部分，非可选后续
- TDD 会捕获这个问题
- 没有测试不能声称完成

**修复：**
```
TDD 循环：
1. 写失败测试
2. 实现使其通过
3. 重构
4. 然后声称完成
```

## 当 Mock 变得过于复杂时

**警告信号：**
- Mock 设置比测试逻辑还长
- Mock 一切才能使测试通过
- Mock 缺少真实组件有的方法
- Mock 更改时测试崩溃

**用户搭档的问题：** "我们在这里需要使用 mock 吗？"

**考虑：** 使用真实组件的集成测试通常比复杂 mock 更简单

## TDD 防止这些反模式

**为什么 TDD 有帮助：**
1. **先写测试** → 迫使你思考你实际在测试什么
2. **看它失败** → 确认测试测试的是真实行为而非 mock
3. **最少实现** → 仅测试方法不会悄悄进入
4. **真实依赖** → 你在 mock 之前看到测试实际需要什么

**如果你在测试 mock 行为，你违反了 TDD** - 你在没有先看到测试对真实代码失败的情况下添加了 mock。

## 快速参考

| 反模式 | 修复 |
|--------|------|
| 断言 mock 元素 | 测试真实组件或取消 mock |
| 生产中的仅测试方法 | 移到测试工具 |
| 不理解就 mock | 先理解依赖，最少 mock |
| 不完整的 mock | 完整镜像真实 API |
| 测试是事后想法 | TDD - 测试优先 |
| 过于复杂的 mock | 考虑集成测试 |

## 危险信号

- 断言检查 `*-mock` 测试 ID
- 方法仅在测试文件中调用
- Mock 设置占测试的 >50%
- 移除 mock 后测试失败
- 无法解释为什么需要 mock
- "为了安全"而 mock

## 底线

**Mock 是隔离的工具，不是测试的对象。**

如果 TDD 揭示你在测试 mock 行为，你走错了。

修复：测试真实行为或质疑你为什么要 mock。
