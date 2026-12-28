package demo.archive;

import demo.model.Order;

/** Historical data has a different retention policy. */
public interface OrderMapper {
    Order findById(long id);
}
