# 登录密码错误调试 - 操作指南

## 📌 当前状态
- **Session ID**: login-password-error
- **Debug Server**: http://127.0.0.1:7777 (已启动)
- **插桩代码**: 已添加到 `My_server/src/domain/use_cases/auth.rs`

## 🔧 需要执行的操作

### Step 1: 重新编译后端（在本地开发环境）

```bash
# 进入服务器项目目录
cd D:\studying\Codecargo\carptms\My_server

# 编译 release 版本（包含调试日志）
cargo build --release

# 或者如果你想在本地测试
cargo run --release
```

**预期输出**：
```
Compiling carptms-server v0.1.0
Finished release [optimized] target(s) in XXs
```

### Step 2: 部署到远程服务器（如果需要）

**方式 A: 如果你在本地运行**
- 编译完成后直接运行 `target/release/carptms-server.exe`
- 确保连接的是本地数据库 (localhost:5432)

**方式 B: 如果需要部署到 115.231.221.70**
1. 将编译好的二进制文件上传到服务器
2. 重启服务
3. 确保数据库配置正确

### Step 3: 复现登录问题

在前端登录页面输入：
- **用户名**: `admin`
- **密码**: `admin123`
- 点击"登录"

### Step 4: 收集日志

**查看后端控制台输出**，应该会看到类似这样的调试信息：

```
=== [DEBUG] 开始登录流程 ===
[DEBUG-H1] 用户名: admin
[DEBUG-H1] 密码长度: 8 字符
[DEBUG-H1] 密码前3字符: ***adm*** (脱敏)
✅ [DEBUG-H2] 用户找到: user_id=1, username=admin
🔐 [DEBUG-H1] 数据库中的密码哈希: $argon2id$v=19$m=19456,t=2,p=1$...
🔐 [DEBUG-H1] 密码哈希长度: 95 字符
🔐 [DEBUG-H1] 密码哈希前缀: Argon2id 格式
🔍 [DEBUG-H1] 使用 Argon2 验证密码...
✅/❌ [DEBUG-H3] Argon2 验证结果: true/false   ← 关键！
🎯 [DEBUG-H1] 最终密码验证结果: true/false       ← 关键！
```

**将完整日志复制发给我**

---

## 🎯 日志分析要点

根据日志输出，我们可以确定：

| 日志模式 | 含义 | 对应假设 |
|---------|------|---------|
| `❌ [DEBUG-H2] 用户不存在` | H2确认：用户查询失败 | 用户名错误或数据库问题 |
| `🔐 密码哈希前缀: ⚠️ 未知格式` | H1确认：密码格式不匹配 | 需要重置密码 |
| `❌ [DEBUG-H3] Argon2 验证结果: false` | H1确认：密码不正确 | 密码确实错误 |
| `✅ [DEBUG-H3] ... result: true` 但最终失败 | H5确认：后续流程问题 | Token生成等 |

---

## 🔄 备选方案：直接重置密码

如果无法重新编译或部署，可以直接用 SQL 重置密码：

```sql
-- 连接数据库
psql -U postgres -d carptms_db

-- 查看当前 admin 用户的密码格式
SELECT user_id, user_name, 
       LEFT(password, 30) as password_prefix,
       CASE 
         WHEN password LIKE '$argon2id$%' THEN 'Argon2id'
         WHEN password LIKE '$2a$%' OR password LIKE '$2b$%' THEN 'bcrypt'
         ELSE 'plaintext/unknown'
       END as hash_type,
       status
FROM users 
WHERE user_name = 'admin';
```

**重置密码为 "123" 的 SQL**（需要先获取正确的 Argon2 哈希值）：

```sql
-- 更新密码（使用下面生成的 Argon2 哈希值）
UPDATE users 
SET password = '<ARGON2_HASH_FOR_123>',
    password_changed_at = NOW(),
    update_time = NOW()
WHERE user_name = 'admin';

-- 验证更新
SELECT user_name, LEFT(password, 30) as new_password_prefix 
FROM users WHERE user_name = 'admin';
```

---

## 📞 需要帮助？

如果在编译或部署过程中遇到问题：
1. 检查 Rust 工具链是否安装 (`rustc --version`)
2. 检查 PostgreSQL 是否运行
3. 检查 .env 文件中的数据库配置

**将完整的错误信息和日志发送给我**
