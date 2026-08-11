//! GB28181 设备目录（Catalog）查询与订阅（Phase 1.2）
//!
//! 实现 GB/T 28181 MANSCDP Catalog 协议：
//! - 目录查询请求构建（平台→设备 `<Query><CmdType>Catalog</CmdType>`）
//! - 目录查询应答解析（设备→平台 `<Response>` + DeviceList）
//! - 目录订阅（事件通知：目录变更/报警/移动位置）
//! - 层级目录模型（行政区划 civil_code：省/市/区 → 业务分组 → 设备/通道）
//!
//! 解析采用轻量标签提取（与 gb28181_ptz 同源），不引入 XML 库依赖。

use serde::{Deserialize, Serialize};

/// 目录项（设备或通道）
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogItem {
    /// 设备/通道 ID（20 位）
    pub device_id: String,
    /// 名称
    pub name: String,
    /// 厂商
    pub manufacturer: Option<String>,
    /// 型号
    pub model: Option<String>,
    /// 归属上级 ID（目录层级）
    pub parent_id: Option<String>,
    /// 状态（ON/OFF/OK）
    pub status: String,
    /// 是否为目录节点（"1"=目录，"0"=设备/通道）
    pub parental: bool,
    /// 行政区划编码（6 位，省/市/区）
    pub civil_code: Option<String>,
    /// 地址
    pub address: Option<String>,
}

impl CatalogItem {
    /// 是否为目录节点（层级目录：省/市/区/业务分组）
    pub fn is_directory(&self) -> bool {
        self.parental
    }
}

/// 目录查询应答
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogResponse {
    /// 命令序列号
    pub sn: u32,
    /// 被查询设备 ID
    pub device_id: String,
    /// 目录项总数
    pub sum_num: u32,
    /// 本条消息携带的目录项
    pub items: Vec<CatalogItem>,
}

/// 目录订阅事件类型
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CatalogEventType {
    /// 目录变更（Catalog）
    Catalog,
    /// 报警事件（Alarm）
    Alarm,
    /// 移动设备位置数据（MobilePosition）
    MobilePosition,
}

impl CatalogEventType {
    pub fn as_str(self) -> &'static str {
        match self {
            CatalogEventType::Catalog => "Catalog",
            CatalogEventType::Alarm => "Alarm",
            CatalogEventType::MobilePosition => "MobilePosition",
        }
    }
}

/// 提取标签文本值（轻量 XML 解析，不支持属性/嵌套同名标签）
fn extract_tag(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{}>", tag);
    let close = format!("</{}>", tag);
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(xml[start..end].trim().to_string())
}

/// 提取带属性的标签内容（如 `<DeviceList Num="4">...</DeviceList>`）
fn extract_tag_with_attrs(xml: &str, tag: &str) -> Option<String> {
    let open_prefix = format!("<{}", tag);
    let start = xml.find(&open_prefix)?;
    let tag_end = xml[start..].find('>')? + start + 1;
    let close = format!("</{}>", tag);
    let end = xml[tag_end..].find(&close)? + tag_end;
    Some(xml[tag_end..end].to_string())
}

/// 按 `<Item>` 块切分 DeviceList 内容
fn split_items(device_list: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut rest = device_list;
    while let Some(start) = rest.find("<Item>") {
        let body_start = start + "<Item>".len();
        if let Some(end_off) = rest[body_start..].find("</Item>") {
            items.push(rest[body_start..body_start + end_off].to_string());
            rest = &rest[body_start + end_off..];
        } else {
            break;
        }
    }
    items
}

/// 构建目录查询请求 MANSCDP（平台→设备）
pub fn build_catalog_query(device_id: &str, sn: u32) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"GB2312\"?>\r\n\
         <Query>\r\n\
         <CmdType>Catalog</CmdType>\r\n\
         <SN>{}</SN>\r\n\
         <DeviceID>{}</DeviceID>\r\n\
         </Query>\r\n",
        sn, device_id
    )
}

/// 构建目录订阅 MANSCDP（作为 SIP SUBSCRIBE 消息体）
///
/// `interval` 为订阅周期（秒）；Catalog 事件无需时间范围，
/// Alarm/MobilePosition 需要 StartDateTime/EndDateTime（此处省略时由设备使用默认）。
pub fn build_catalog_subscribe(
    device_id: &str,
    sn: u32,
    event_type: CatalogEventType,
    interval_secs: u32,
) -> String {
    let mut body = format!(
        "<?xml version=\"1.0\" encoding=\"GB2312\"?>\r\n\
         <Query>\r\n\
         <CmdType>{}</CmdType>\r\n\
         <SN>{}</SN>\r\n\
         <DeviceID>{}</DeviceID>\r\n",
        event_type.as_str(),
        sn,
        device_id
    );
    if event_type != CatalogEventType::Catalog {
        body.push_str(&format!("<StartDateTime></StartDateTime>\r\n"));
        body.push_str(&format!("<EndDateTime></EndDateTime>\r\n"));
    }
    body.push_str(&format!("<Interval>{}</Interval>\r\n", interval_secs));
    body.push_str("</Query>\r\n");
    body
}

/// 解析单个 Item XML 片段
fn parse_item(item_xml: &str) -> Option<CatalogItem> {
    let device_id = extract_tag(item_xml, "DeviceID")?;
    let name = extract_tag(item_xml, "Name").unwrap_or_default();
    let status = extract_tag(item_xml, "Status").unwrap_or_else(|| "OFF".to_string());
    let parental = extract_tag(item_xml, "Parental")
        .map(|v| v == "1")
        .unwrap_or(false);
    Some(CatalogItem {
        device_id,
        name,
        manufacturer: extract_tag(item_xml, "Manufacturer"),
        model: extract_tag(item_xml, "Model"),
        parent_id: extract_tag(item_xml, "ParentID"),
        status,
        parental,
        civil_code: extract_tag(item_xml, "CivilCode"),
        address: extract_tag(item_xml, "Address"),
    })
}

/// 解析目录查询应答 MANSCDP（设备→平台 `<Response>`）
pub fn parse_catalog_response(xml: &str) -> Option<CatalogResponse> {
    let cmd_type = extract_tag(xml, "CmdType")?;
    if cmd_type != "Catalog" {
        return None;
    }
    let sn: u32 = extract_tag(xml, "SN")?.parse().ok()?;
    let device_id = extract_tag(xml, "DeviceID")?;
    let sum_num: u32 = extract_tag(xml, "SumNum")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);

    let items = extract_tag_with_attrs(xml, "DeviceList")
        .map(|list| {
            split_items(&list)
                .iter()
                .filter_map(|item| parse_item(item))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    Some(CatalogResponse {
        sn,
        device_id,
        sum_num,
        items,
    })
}

/// 层级目录树节点
#[derive(Debug, Clone, Default)]
pub struct CatalogTree {
    /// 根节点下的所有目录项（按 device_id 索引）
    items: std::collections::HashMap<String, CatalogItem>,
}

impl CatalogTree {
    pub fn new() -> Self {
        Self::default()
    }

    /// 合并一次目录应答（多次应答分片上报时增量合并）
    pub fn merge(&mut self, response: &CatalogResponse) {
        for item in &response.items {
            self.items.insert(item.device_id.clone(), item.clone());
        }
    }

    /// 获取指定节点的直接子节点（目录层级：省/市/区/分组 → 设备/通道）
    pub fn children_of(&self, parent_id: &str) -> Vec<&CatalogItem> {
        self.items
            .values()
            .filter(|item| item.parent_id.as_deref() == Some(parent_id))
            .collect()
    }

    /// 获取所有目录节点（parental=1）
    pub fn directories(&self) -> Vec<&CatalogItem> {
        self.items.values().filter(|item| item.parental).collect()
    }

    /// 获取所有设备/通道节点（parental=0）
    pub fn devices(&self) -> Vec<&CatalogItem> {
        self.items.values().filter(|item| !item.parental).collect()
    }

    /// 按行政区划编码前缀过滤（如 "3301" 匹配杭州市下所有节点）
    pub fn by_civil_code_prefix(&self, prefix: &str) -> Vec<&CatalogItem> {
        self.items
            .values()
            .filter(|item| {
                item.civil_code
                    .as_deref()
                    .map(|c| c.starts_with(prefix))
                    .unwrap_or(false)
            })
            .collect()
    }

    /// 目录项总数
    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_RESPONSE: &str = r#"<?xml version="1.0"?>
<Response>
<CmdType>Catalog</CmdType>
<SN>12</SN>
<DeviceID>34020000002000000001</DeviceID>
<SumNum>2</SumNum>
<DeviceList Num="2">
<Item>
<DeviceID>34020000002150000001</DeviceID>
<Name>杭州西湖区分组</Name>
<Parental>1</Parental>
<ParentID>34020000002000000001</ParentID>
<CivilCode>330106</CivilCode>
<Status>OK</Status>
</Item>
<Item>
<DeviceID>34020000001320000001</DeviceID>
<Name>一号车摄像机</Name>
<Manufacturer>Hikvision</Manufacturer>
<Model>DS-2CD</Model>
<Parental>0</Parental>
<ParentID>34020000002150000001</ParentID>
<CivilCode>330106</CivilCode>
<Address>西湖区</Address>
<Status>ON</Status>
</Item>
</DeviceList>
</Response>"#;

    #[test]
    fn test_build_catalog_query() {
        let xml = build_catalog_query("34020000002000000001", 5);
        assert!(xml.contains("<CmdType>Catalog</CmdType>"));
        assert!(xml.contains("<SN>5</SN>"));
        assert!(xml.contains("<DeviceID>34020000002000000001</DeviceID>"));
    }

    #[test]
    fn test_build_catalog_subscribe() {
        let xml = build_catalog_subscribe("34020000002000000001", 6, CatalogEventType::Alarm, 30);
        assert!(xml.contains("<CmdType>Alarm</CmdType>"));
        assert!(xml.contains("<Interval>30</Interval>"));
        assert!(xml.contains("<StartDateTime>"));

        let cat = build_catalog_subscribe("34020000002000000001", 7, CatalogEventType::Catalog, 60);
        assert!(!cat.contains("<StartDateTime>"));
    }

    #[test]
    fn test_parse_catalog_response() {
        let resp = parse_catalog_response(SAMPLE_RESPONSE).expect("parse catalog");
        assert_eq!(resp.sn, 12);
        assert_eq!(resp.device_id, "34020000002000000001");
        assert_eq!(resp.sum_num, 2);
        assert_eq!(resp.items.len(), 2);
        assert!(resp.items[0].parental);
        assert_eq!(resp.items[1].manufacturer.as_deref(), Some("Hikvision"));
        assert_eq!(resp.items[1].status, "ON");
    }

    #[test]
    fn test_parse_wrong_cmdtype() {
        let xml = "<Response><CmdType>Keepalive</CmdType><SN>1</SN></Response>";
        assert!(parse_catalog_response(xml).is_none());
    }

    #[test]
    fn test_catalog_tree_hierarchy() {
        let resp = parse_catalog_response(SAMPLE_RESPONSE).expect("parse catalog");
        let mut tree = CatalogTree::new();
        tree.merge(&resp);
        // 重复合并幂等
        tree.merge(&resp);
        assert_eq!(tree.len(), 2);

        let root_children = tree.children_of("34020000002000000001");
        assert_eq!(root_children.len(), 1);
        assert!(root_children[0].is_directory());

        let leaf_children = tree.children_of("34020000002150000001");
        assert_eq!(leaf_children.len(), 1);
        assert_eq!(leaf_children[0].name, "一号车摄像机");

        assert_eq!(tree.directories().len(), 1);
        assert_eq!(tree.devices().len(), 1);
        assert_eq!(tree.by_civil_code_prefix("3301").len(), 2);
        assert!(tree.by_civil_code_prefix("1100").is_empty());
    }
}
