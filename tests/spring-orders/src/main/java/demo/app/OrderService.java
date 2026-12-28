package demo.app;

import demo.model.Order;
import java.util.List;

public interface OrderService {
    Order detail(long id);
    List<Order> recent(long buyer, int limit);
    boolean pay(long id);
}
