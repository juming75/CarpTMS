$secPassword = ConvertTo-SecureString 'Ju!ctyun' -AsPlainText -Force
$cred = New-Object System.Management.Automation.PSCredential('Administrator', $secPassword)
$session = New-PSSession -ComputerName 115.231.221.70 -Credential $cred -Authentication Negotiate

Invoke-Command -Session $session -ScriptBlock {
    $psqlPath = "D:\Program Files\PostgreSQL\16\bin\psql.exe"
    
    Write-Output '=== Fix 1: 添加 terminal_no 列到 vehicles 表 ==='
    & $psqlPath -U postgres -d carptms -c "ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS terminal_no VARCHAR(100);" 2>&1
    & $psqlPath -U postgres -d carptms -c "UPDATE vehicles SET terminal_no = device_id WHERE terminal_no IS NULL AND device_id IS NOT NULL;" 2>&1
    & $psqlPath -U postgres -d carptms -c "SELECT vehicle_id, license_plate, device_id, terminal_no FROM vehicles;" 2>&1
    
    Write-Output ''
    Write-Output '=== Fix 2: 添加 terminal_no 列到 vehicle_terminals 表 ==='
    & $psqlPath -U postgres -d carptms -c "ALTER TABLE vehicle_terminals ADD COLUMN IF NOT EXISTS terminal_no VARCHAR(100);" 2>&1
    & $psqlPath -U postgres -d carptms -c "UPDATE vehicle_terminals SET terminal_no = phone_no WHERE terminal_no IS NULL AND phone_no IS NOT NULL;" 2>&1
    & $psqlPath -U postgres -d carptms -c "SELECT id, vehicle_id, phone_no, terminal_no FROM vehicle_terminals;" 2>&1
    
    Write-Output ''
    Write-Output '=== Fix 3: 注册未匹配的终端 013060400124 ==='
    # 为 013060400124 创建新车辆记录并绑定终端
    & $psqlPath -U postgres -d carptms -c @"
INSERT INTO vehicles (vehicle_name, license_plate, vehicle_type, status, online_status, terminal_no, device_id)
VALUES ('TEMP001 Terminal', 'TEMP001', '未知', 1, 'online', '013060400124', '013060400124')
ON CONFLICT DO NOTHING;
"@ 2>&1
    
    & $psqlPath -U postgres -d carptms -c @"
INSERT INTO vehicle_terminals (vehicle_id, phone_no, terminal_no, protocol_version, is_primary, status, sim_card_no)
SELECT vehicle_id, '013060400124', '013060400124', '2013', true, 1, '013060400124'
FROM vehicles WHERE terminal_no = '013060400124'
ON CONFLICT (phone_no) DO NOTHING;
"@ 2>&1
    
    Write-Output ''
    Write-Output '=== Fix 4: 注册已在线的 18282072667 关联车辆（更新 terminal_no）==='
    & $psqlPath -U postgres -d carptms -c "UPDATE vehicles SET terminal_no = '18282072667' WHERE vehicle_id = 1;" 2>&1
    & $psqlPath -U postgres -d carptms -c "UPDATE vehicles SET terminal_no = '078044090363' WHERE vehicle_id = 2;" 2>&1
    
    Write-Output ''
    Write-Output '=== 验证最终数据 ==='
    & $psqlPath -U postgres -d carptms -c "SELECT vehicle_id, vehicle_name, license_plate, terminal_no, online_status FROM vehicles;" 2>&1
    & $psqlPath -U postgres -d carptms -c "SELECT id, vehicle_id, phone_no, terminal_no, is_primary FROM vehicle_terminals;" 2>&1
}

Remove-PSSession $session
