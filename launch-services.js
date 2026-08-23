// launch-services.js — 启动后端 + 前端（Node.js spawn detached 模式）
// 跨平台稳定：spawn 时 stdio='ignore' + detached:true → 子进程组独立，即使父进程退出也不被回收
// 等价于昨天 VS Code/cmd.exe 手动启动的效果，只是自动化了
const { spawn } = require('node:child_process');
const fs = require('node:fs');
const path = require('node:path');
const deployDir = 'D:/studying/Codecargo/carptms';
const logDir    = path.join(deployDir, 'logs');
if (!fs.existsSync(logDir)) fs.mkdirSync(logDir, { recursive: true });
const ts = new Date();
const pad = (n) => String(n).padStart(2, '0');
const TS = `${ts.getFullYear()}${pad(ts.getMonth()+1)}${pad(ts.getDate())}_${pad(ts.getHours())}${pad(ts.getMinutes())}${pad(ts.getSeconds())}`;

function stdio(logPrefix) {
    const out = fs.openSync(path.join(logDir, `${logPrefix}-stdout-${TS}.log`), 'a');
    const err = fs.openSync(path.join(logDir, `${logPrefix}-stderr-${TS}.log`), 'a');
    return ['ignore', out, err];
}

function launch(name, cmd, args, opts) {
    console.log(`[LAUNCH] ${name}  cmd=${cmd}  args=${args.join(' ')}  cwd=${opts.cwd}`);
    const p = spawn(cmd, args, {
        cwd: opts.cwd,
        stdio: stdio(name),
        detached: true,     // 关键：创建独立进程组 (Windows Job object 归子进程自己)
        windowsHide: false, // 显示最小化窗口 (让 is_terminal=true → ctrl_c 正常)
        env: {
            ...process.env,
            ...(opts.env || {}),
        },
    });
    p.unref();           // 关键：父进程退出不等待子进程
    fs.writeFileSync(path.join(deployDir, `${name}.pid`), String(p.pid), 'ascii');
    console.log(`  → PID=${p.pid}  detached & unreffed (won't be killed when launcher exits)`);
    // 5s 后检查进程是否立即可运行
    setTimeout(() => {
        try { process.kill(p.pid, 0); console.log(`  [OK] ${name} PID=${p.pid} alive`); }
        catch (_) { console.error(`  [FAIL] ${name} PID=${p.pid} died within 5s! Check ${name}-stderr-${TS}.log`); process.exitCode = 2; }
    }, 5000);
    return p.pid;
}

// 1. 后端
launch('carptms-backend',
    path.join(deployDir, 'carptms_server.exe'),
    [],
    {
        cwd: path.join(deployDir, 'My_server'),  // ★ 关键：CWD=My_server → .env 命中
        env: {
            RUST_BACKTRACE: '1',
            RUST_LOG: 'warn,carptms::video=trace,carptms::protocols::jt1078=info',
        },
    }
);

// 2. 前端 (等 2s 避免锁冲突)
setTimeout(() => {
    const npmCmd = process.platform === 'win32' ? 'npm.cmd' : 'npm';
    launch('carptms-frontend',
        npmCmd,
        ['run', 'dev'],
        {
            cwd: path.join(deployDir, 'My_client'),
            env: {},
        }
    );
}, 2000);

// launcher 10s 后主动退出 —  detached + unreffed 的子进程不受影响继续跑
setTimeout(() => {
    console.log('\nLauncher exiting in 3s (children detached + unreffed will continue to run)');
    setTimeout(() => process.exit(0), 3000);
}, 10000);
