# Spring Boot 订单服务

在 Alula 打开含 pom.xml 的 spring-orders 目录。用 ⇧⌘F 搜索 [OrderController.java](src/main/java/demo/api/OrderController.java)，回车打开。可先关闭语言服务器检查内置导航，再用 JDT LS 复测。⌥⌘← 返回，⌥⌘→ 前进，⌥F7 单独查引用。

| 操作 | 预期落点 |
| --- | --- |
| ⌘ 点击 @ReadOrder | 自定义组合注解 ReadOrder.java |
| ⌘ 点击 service.detail 的方法名，再在接口方法上 ⌥⌘ 点击 | OrderService.detail → OrderServiceImpl.detail |
| ⌘ 点击实现类 Javadoc 的 #findById，或普通注释中的 #markPaid | demo.store.OrderMapper 的对应方法，避开 demo.archive 中的同名接口 |
| ⌘ 点击 Mapper 中 findById 的声明 | [PurchaseQueries.xml](src/main/resources/mapper/PurchaseQueries.xml) 中同名 select |
| ⌘ 点击 XML 的 refid 或 resultMap 值 | 当前文件中的 columns 或 orderRow |
| ⌘ 点击 select 的 id 值，或 resultMap 的 type 值 | 对应 Java 方法或 Order 类 |
| ⌥⌘ 点击 Mapper 中的 paidCount 方法名 | 方法上方的 @Select |

[集成测试](src/test/java/demo/OrderFlowTest.java) 用 Spring Boot 2.7.18、MyBatis 和内存 H2 检查查询、分页与幂等支付。在项目根目录用 JDK 8 和 Maven 执行 `mvn test`。测试无需外部数据库，不监听 HTTP 端口。
