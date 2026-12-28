package demo.app;

import demo.model.Order;
import demo.store.OrderMapper;
import java.util.List;
import org.springframework.stereotype.Service;
import org.springframework.transaction.annotation.Transactional;

@Service
public class OrderServiceImpl implements OrderService {
    private final OrderMapper orders;

    public OrderServiceImpl(OrderMapper orders) {
        this.orders = orders;
    }

    /** 订单查询 🧾 {@link OrderMapper#findById(long)} */
    @Override
    public Order detail(long id) {
        return orders.findById(id);
    }

    @Override
    public List<Order> recent(long buyer, int limit) {
        return orders.recent(buyer, Math.min(Math.max(limit, 1), 50));
    }

    // 仅 NEW 可以付款，参见 OrderMapper#markPaid
    @Override
    @Transactional
    public boolean pay(long id) {
        return orders.markPaid(id) == 1;
    }
}
