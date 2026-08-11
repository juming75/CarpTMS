# CarpTMS 开发原则

> 基于 572+ 类型错误的修复经验提炼，指导后续开发

---

## 一、铁律（必须遵守）

### 原则 1：API 返回类型 = 数据本身

```typescript
// ✅ 正确：返回数据本身，不包裹 ApiResponse
export const api = {
  getAll: async (): Promise<User[]> => {
    return await api.get<User[]>('/api/users') as unknown as User[];
  }
};

// ❌ 错误：拦截器已解包，Promise<ApiResponse<T>> 运行时实际返回 T
```

**为什么**：`apiClient.ts` 的响应拦截器在运行时把 `AxiosResponse<T>` 解包为 `T`。

### 原则 2：catch 中的 error 必须先判断再使用

```typescript
// ✅ 正确
try { ... }
catch (error: unknown) {
  const msg = error instanceof Error ? error.message : String(error);
  // 或：const msg = (error as Error).message;
}

// ❌ 错误
catch (error) { console.log(error.message); }
```

### 原则 3：接口字段用可选标记表达不确定性

```typescript
// ✅ 正确：明确标注可选
interface Item {
  time?: string;        // 可能为 undefined
  name: string;         // 确定存在
}

// ❌ 错误：声明为 string 但实际可能是 undefined
interface Item { time: string; }
```

### 原则 4：提交前零类型错误

```bash
# 每次提交前必须运行
npx vue-tsc --noEmit    # 必须 0 errors
npm run lint             # 必须 0 warnings
```

---

## 二、惯例（强烈建议）

### 原则 5：为所有 API 调用添加类型断言

```typescript
// ✅ 正确：给 api 返回值加具体类型
const res = await api.get('/api/vehicles') as { items: Vehicle[] };

// ❌ 错误：依赖自动推断，导致 unknown
const res = await api.get('/api/vehicles');
```

### 原则 6：首选 `??` 和 `?.`，次选 `||`

```typescript
// ✅ 正确
const name = user.name ?? '未知';
const first = list?.[0];

// ❌ 错误：可能触发 Cannot read properties of undefined
const name = user.name;
```

### 原则 7：移除未使用的导入和变量

```typescript
// ✅ 正确：VS Code 灰色的 import 立即删除
// ✅ 正确：未调用的函数立即删除
// ✅ 正确：形参不用时加 _ 前缀
watch(() => props.value, (_newVal) => { ... });  // 而不是 (newVal)
```

### 原则 8：第三方库的 `as any` 需要注释

```typescript
// ✅ 正确：标注原因
const layer = new VectorLayer({ ... }) as any; // OL9 类型签名不兼容 RemoveLayer 参数

// ❌ 错误：无注释的 as any
```

---

## 三、检查清单（代码审查用）

提交前自问：

- [ ] API 函数返回 `Promise<T>` 而非 `Promise<ApiResponse<T>>`？
- [ ] 所有 `api.get/post/put/delete` 返回值都有类型断言？
- [ ] catch 块正确处理了 `unknown`？
- [ ] 接口字段用 `?` 标记了可选值？
- [ ] 没有灰色（未使用）的导入和变量？
- [ ] `as any` 都有注释说明原因？
- [ ] `vue-tsc --noEmit` 通过？
- [ ] `npm run lint` 通过？

---

## 四、一句话速记

| 场景 | 原则 |
|------|------|
| 调 API | `Promise<T>` + `as unknown as T` |
| 接错误 | `instanceof Error` 先判断 |
| 写接口 | 不确定就加 `?` |
| 取值时 | 用 `??` 给默认值 |
| 提交前 | `vue-tsc --noEmit` 验一下 |