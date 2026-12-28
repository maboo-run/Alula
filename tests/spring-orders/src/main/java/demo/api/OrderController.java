package demo.api;

import demo.app.OrderService;
import demo.model.Order;
import java.util.List;
import org.springframework.web.bind.annotation.*;

@RestController
@RequestMapping("/orders")
public class OrderController {
    private final OrderService service;

    public OrderController(OrderService service) {
        this.service = service;
    }

    @ReadOrder
    public Order detail(@PathVariable("id") long id) {
        return service.detail(id);
    }

    @GetMapping
    public List<Order> recent(@RequestParam("buyer") long buyer,
                              @RequestParam("limit") int limit) {
        return service.recent(buyer, limit);
    }

    @PostMapping("/{id}/payment")
    public boolean pay(@PathVariable("id") long id) {
        return service.pay(id);
    }
}
