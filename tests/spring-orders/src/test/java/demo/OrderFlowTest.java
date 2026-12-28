package demo;

import demo.api.OrderController;
import demo.store.OrderMapper;
import org.junit.Test;
import org.springframework.boot.WebApplicationType;
import org.springframework.boot.builder.SpringApplicationBuilder;
import org.springframework.context.ConfigurableApplicationContext;
import static org.junit.Assert.*;

public class OrderFlowTest {
    @Test
    public void checkout() {
        try (ConfigurableApplicationContext ctx = new SpringApplicationBuilder(OrdersApplication.class)
                .web(WebApplicationType.NONE).run()) {
            OrderController api = ctx.getBean(OrderController.class);
            OrderMapper dao = ctx.getBean(OrderMapper.class);
            assertEquals(320, api.detail(1).cents);
            assertNull(api.detail(99));
            assertEquals(2, api.recent(20, 99).size());
            assertEquals(2L, api.recent(20, 0).get(0).id);
            assertEquals(1, dao.paidCount());
            assertTrue(api.pay(1));
            assertFalse(api.pay(1));
            assertFalse(api.pay(99));
            assertEquals("PAID", api.detail(1).state);
            assertEquals(2, dao.paidCount());
        }
    }
}
